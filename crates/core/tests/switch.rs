//! Switching the engine of an agent: the owner's order of engines, who may change it, what an
//! agent can be switched to and what is refused before anything is stopped. Real Core behind its
//! socket, with a fake program for each engine.

mod common;
use common::direct::{id_of, old_runner, rig, rig_with, RemoteHost, Rig, Yard};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_core::peer;
use switchyard_proto::{
    error_code, AgentKind, Launch, RpcError, Session, SessionState, SwitchPhase, Switching,
};

const REFUSAL: &str = "Only the owner chooses which engine an agent goes on with.";

/// A call from a process of an agent. Core cannot name the caller here, so it is refused as one.
async fn from_an_agent(api: &impl Api, method: &str, params: Value) -> Result<Value, RpcError> {
    let call = Call::parse(method, &params).unwrap();
    peer::serve(None, api.call(&Scope::Local, call)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owners_order_keeps_the_first_entry_and_names_every_engine() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let sent = json!({"on": true, "order": [
        {"agent": "codex", "use": true},
        {"agent": "codex", "use": false},
        {"agent": "claude", "use": false}
    ]});
    let kept = json!({"on": true, "order": [
        {"agent": "codex", "use": true},
        {"agent": "claude", "use": false},
        {"agent": "opencode", "use": false}
    ]});
    let session = rig
        .ok("sessions.on_limit", json!({"id": id, "on_limit": sent}))
        .await;
    assert_eq!(session["on_limit"], kept, "{session}");

    rig.stop_core().await;
    rig.start_core().await;
    assert_eq!(rig.session(&id).await["on_limit"], kept);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_its_own_order_an_agent_is_back_on_settings() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let own = json!({"on": true, "order": [{"agent": "opencode", "use": true}]});
    rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
        .await;

    let back = rig.ok("sessions.on_limit", json!({"id": id})).await;
    assert!(back.get("on_limit").is_none(), "{back}");
    assert!(rig.session(&id).await.get("on_limit").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_sets_the_engine_of_an_agent() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();

    let change = json!({"id": id, "on_limit": {"on": true, "order": []}});
    let refused = from_an_agent(&*engine, "sessions.on_limit", change)
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert_eq!(refused.message, REFUSAL);
    assert!(rig.session(&id).await.get("on_limit").is_none());

    let settings = rig.ok("settings.get", Value::Null).await;
    let mut changed = settings.clone();
    changed["on_limit"] = json!({"on": true, "order": []});
    let refused = from_an_agent(&*engine, "settings.save", json!({"settings": changed}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert_eq!(refused.message, REFUSAL);
    assert_eq!(
        rig.ok("settings.get", Value::Null).await["on_limit"],
        settings["on_limit"]
    );

    from_an_agent(
        &*engine,
        "settings.save",
        json!({"settings": settings.clone()}),
    )
    .await
    .expect("a save that sends the stored order is not refused");
    let mut left_out = settings.clone();
    left_out.as_object_mut().unwrap().remove("on_limit");
    from_an_agent(&*engine, "settings.save", json!({"settings": left_out}))
        .await
        .expect("a save that leaves the order out is not refused");

    let mut by_owner = settings.clone();
    by_owner["on_limit"] = json!({"on": true, "order": []});
    rig.ok("settings.save", json!({"settings": by_owner})).await;
    assert_eq!(
        rig.ok("settings.get", Value::Null).await["on_limit"]["on"],
        true
    );
}

/// A program of one engine: it answers what Core asks of it, and runs an agent as `cli.sh` does.
/// A file `<name>-signed-out` in `root` makes it say that nobody is logged in.
fn engine_program(root: &Path, name: &str) -> String {
    let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli.sh");
    let version = match name {
        "claude" => "2.1.0 (Claude Code)",
        "codex" => "codex-cli 0.163.0",
        _ => "opencode v2.6.7",
    };
    let out = root.join(format!("{name}-signed-out"));
    let script = format!(
        r#"#!/bin/sh
case "$1" in
--version) echo >> "{checks}"; [ -f "{slow}" ] && {{ touch "{slow}-running"; sleep 2; }}; [ -f "{broken}" ] && exit 1
  [ -f "{old}" ] && {{ echo "opencode v0.0.1"; exit 0; }}; echo "{version}"; exit 0 ;;
auth)
  [ "{name}" = opencode ] && {{ echo '[]'; exit 0; }}
  if [ -f "{out}" ]; then echo '{{"loggedIn": false}}'; else echo '{{"loggedIn": true}}'; fi
  exit 0 ;;
login) [ -f "{out}" ] && exit 1; exit 0 ;;
--help) exec "{cli}" "$@" ;;
esac
if [ -f "{fails}" ]; then mkdir -p .switchyard; touch .switchyard/ready; sleep 1; exit 1; fi
exec "{cli}" "$@"
"#,
        out = out.display(),
        cli = cli.display(),
        fails = root.join(format!("{name}-fails")).display(),
        slow = root.join(format!("{name}-slow")).display(),
        checks = root.join(format!("{name}-checks")).display(),
        broken = root.join(format!("{name}-broken")).display(),
        old = root.join(format!("{name}-old")).display(),
    );
    let path: PathBuf = root.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

/// `yard conversation` prints `opencode.jsonl` of the test, after `reading-takes` seconds.
fn yard_program(root: &Path) -> PathBuf {
    let path = root.join("yard");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = conversation ] || exit 0\n\
         [ -f '{root}/reading-takes' ] && sleep \"$(cat '{root}/reading-takes')\"\n\
         cat '{root}/opencode.jsonl' 2>/dev/null\nexit 0\n",
        root = root.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn engines_rig_without(missing: &str) -> Rig {
    rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        let program = |name: &str| match name == missing {
            true => Some(root.join("not-there").display().to_string()),
            false => Some(engine_program(&root, name)),
        };
        c.claude_executable = program("claude");
        c.codex_executable = program("codex");
        c.opencode_executable = program("opencode");
        c.yard_binary = yard_program(&root);
    })
    .await
}

async fn engines_rig() -> Rig {
    engines_rig_without("").await
}

/// The error of a `switch_engine` of `id` to Codex, with whatever else is sent.
async fn switch_error(rig: &mut Rig, id: &str, extra: Value) -> Value {
    let mut params = json!({"id": id, "agent": "codex"});
    for (key, value) in extra.as_object().unwrap() {
        params[key] = value.clone();
    }
    let answer = rig.client.call(1, "sessions.switch_engine", params).await;
    assert!(answer.get("error").is_some(), "should be refused: {answer}");
    answer["error"].clone()
}

fn option<'a>(options: &'a Value, agent: &str) -> &'a Value {
    options
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["agent"] == agent)
        .unwrap_or_else(|| panic!("no {agent}: {options}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_is_not_installed_changes_nothing() {
    let mut rig = engines_rig_without("codex").await;
    let id = id_of(&rig.scratch(json!({})).await);
    let before = rig.session(&id).await;

    let options = rig.ok("sessions.switch_options", json!({"id": id})).await;
    let codex = option(&options, "codex");
    assert_eq!(codex["available"], false, "{options}");
    assert!(codex["reason"].as_str().unwrap().contains("codex"));
    assert_eq!(option(&options, "opencode")["available"], true);

    let error = switch_error(&mut rig, &id, json!({"when": "now"})).await;
    assert_eq!(error["code"], error_code::CONFLICT, "{error}");
    assert_eq!(error["data"]["why"], "unavailable", "{error}");
    assert_eq!(error["message"], codex["reason"]);
    assert_eq!(rig.session(&id).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_engine_is_available_with_a_warning() {
    let mut rig = engines_rig().await;
    std::fs::write(rig.root.join("codex-signed-out"), "").unwrap();
    let id = id_of(&rig.scratch(json!({})).await);

    let options = rig.ok("sessions.switch_options", json!({"id": id})).await;
    let agents: Vec<&Value> = options
        .as_array()
        .unwrap()
        .iter()
        .map(|option| &option["agent"])
        .collect();
    assert_eq!(agents, ["codex", "opencode"], "not the working engine");
    let codex = option(&options, "codex");
    assert_eq!(codex["available"], true, "{options}");
    assert!(codex["warning"].as_str().unwrap().contains("Codex"));
    assert!(codex.get("reason").is_none(), "{options}");
    assert!(option(&options, "opencode").get("warning").is_none());

    let before = rig.session(&id).await;
    let after = rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    assert_eq!(after, before, "there is no switch to cancel");

    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_agent_needs_when() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let _yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");

    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["code"], error_code::CONFLICT, "{error}");
    assert_eq!(error["data"]["why"], "working", "{error}");
    let asked = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    rig.event(&id, "PermissionRequest", asked).await;
    assert_eq!(rig.session(&id).await["state"], "waiting_on_me");
    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["data"]["why"], "working", "{error}");

    // A turn that ends with a question is over too.
    let last = json!({"last_assistant_message": "Shall I go on?"});
    rig.event(&id, "Stop", json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", last).await;
    assert!(rig.session(&id).await.get("question").is_some());
    switch(&mut rig, &id, "codex", json!({})).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_under_way_is_busy() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let _switching = engine.switch_for_test(&id).unwrap();

    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["code"], error_code::CONFLICT, "{error}");
    assert_eq!(error["data"]["why"], "busy", "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_process_is_refused() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();

    let call = json!({"id": id, "agent": "codex"});
    let refused = from_an_agent(&*engine, "sessions.switch_engine", call)
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert_eq!(refused.message, REFUSAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn review_and_done_cannot_switch() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    for state in [SessionState::Review, SessionState::Done] {
        rig.stop_core().await;
        let store = rig.store();
        let mut session = store.get_session(&id).unwrap().unwrap();
        session.state = state;
        store.upsert_session(&session).unwrap();
        drop(store);
        rig.start_core().await;

        let error = switch_error(&mut rig, &id, json!({})).await;
        assert_eq!(error["code"], error_code::CONFLICT, "{state:?}: {error}");
        assert!(error.get("data").is_none(), "{state:?}: {error}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_with_an_older_runner_is_told_to_update() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let mut host = host.unwrap();
    rig.add_host("box").await;
    let id = id_of(&rig.scratch(json!({"host": "box"})).await);
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    old_runner(&host);
    rig.wait_host("box", "needs_update").await;
    let update = "Update Switchyard on this computer to switch the engine.";

    let options = rig.ok("sessions.switch_options", json!({"id": id})).await;
    for agent in ["codex", "opencode"] {
        assert_eq!(option(&options, agent)["available"], false, "{options}");
        assert_eq!(option(&options, agent)["reason"], update, "{options}");
    }
    let error = switch_error(&mut rig, &id, json!({"when": "now"})).await;
    assert_eq!(error["data"]["why"], "unavailable", "{error}");
    assert_eq!(error["message"], update);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_from_before_that_may_lack_a_part_is_said() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let _yard = rig.yard(&id).await;
    let log = rig.conversation_files().join(format!("fake/{id}.jsonl"));
    common::direct::until("the conversation is written", || log.exists()).await;
    let an_hour_ago = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(an_hour_ago)
        .unwrap();
    rig.event(&id, "Stop", json!({})).await;
    // Only a record from before conversations were followed names none.
    rig.stop_core().await;
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.conversation_id = None;
    store.upsert_session(&session).unwrap();
    drop(store);
    rig.start_core().await;

    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["code"], error_code::CONFLICT, "{error}");
    assert_eq!(error["data"]["why"], "gaps", "{error}");
    let gaps = error["data"]["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 1, "{error}");
    assert!(gaps[0].as_str().unwrap().contains("Claude Code"), "{error}");

    switch(
        &mut rig,
        &id,
        "codex",
        json!({"accept_gaps": true, "when": "now"}),
    )
    .await;
    switched(&mut rig, &id, "codex").await;
}

// ---- the switch ----

const TASK: &str = "Fix the login timeout";

async fn switch(rig: &mut Rig, id: &str, to: &str, extra: Value) -> Value {
    let mut params = json!({"id": id, "agent": to});
    for (key, value) in extra.as_object().unwrap() {
        params[key] = value.clone();
    }
    rig.ok("sessions.switch_engine", params).await
}

async fn switched(rig: &mut Rig, id: &str, to: &str) -> Value {
    rig.wait_for(id, "switched", |s| {
        s["agent"] == to && s.get("switching").is_none()
    })
    .await
}

async fn asks(rig: &mut Rig, id: &str) -> Value {
    rig.wait_for(id, "asked", |s| s["switching"]["phase"] == "asks")
        .await
}

fn folder(session: &Value) -> PathBuf {
    PathBuf::from(session["path"].as_str().unwrap())
}

fn history(session: &Value) -> String {
    let id = session["id"].as_str().unwrap();
    common::direct::file(session, &format!("handover-{id}.md"))
}

/// An event of the run that `launch` started: a switched agent takes no other.
async fn event_of(rig: &mut Rig, id: &str, launch: &Launch, event: &str, payload: Value) {
    let params = json!({"session_id": id, "event": event, "payload": payload,
                        "run_id": launch.env["SWITCHYARD_RUN_ID"]});
    rig.ok("hook.event", params).await;
}

fn line(time: &str, value: Value) -> String {
    let mut value = value;
    value["timestamp"] = json!(time);
    format!("{value}\n")
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Writes the conversation of the working engine, in which the owner said `said`, and ends a turn.
async fn talk(rig: &mut Rig, id: &str, launch: &Launch, said: &str, time: &str) {
    let session = rig.session(id).await;
    match session["agent"].as_str().unwrap() {
        "claude" => {
            let conversation = session["conversation_id"].as_str().unwrap().to_string();
            let projects = rig.conversation_files().join("fake");
            std::fs::create_dir_all(&projects).unwrap();
            let said = json!({"type": "user", "message": {"role": "user", "content": said}});
            std::fs::write(
                projects.join(format!("{conversation}.jsonl")),
                line(time, said),
            )
            .unwrap();
        }
        "codex" => {
            let conversation = session["conversation_id"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let sessions = rig.cfg.home.join(".codex/sessions/2026/01/02");
            std::fs::create_dir_all(&sessions).unwrap();
            let said = json!({"type": "event_msg",
                              "payload": {"type": "user_message", "message": said}});
            std::fs::write(
                sessions.join(format!("rollout-2026-01-02T03-04-05-{conversation}.jsonl")),
                line(time, said),
            )
            .unwrap();
            let started = json!({"session_id": conversation, "source": "resume"});
            event_of(rig, id, launch, "SessionStart", started).await;
        }
        _ => {
            let said = json!({"at": time, "who": "owner", "text": said});
            std::fs::write(rig.root.join("opencode.jsonl"), format!("{said}\n")).unwrap();
        }
    }
    event_of(rig, id, launch, "UserPromptSubmit", json!({})).await;
    event_of(rig, id, launch, "Stop", json!({})).await;
}

/// What the program of this launch was really given: its arguments as it wrote them down, and
/// for OpenCode the message that `yard run` sends to its server.
async fn received(session: &Value, launch: &Launch) -> String {
    let program = launch.argv[0].rsplit('/').next().unwrap();
    // OpenCode's message is not among its arguments; those are waited for all the same.
    let message = launch
        .helper
        .as_ref()
        .and_then(|h| h.first_message.clone().or(h.next_message.clone()));
    let state = folder(session).join(".switchyard");
    let given: String = launch.argv[1..].iter().map(|a| format!("{a}\n")).collect();
    common::direct::until("the program has its arguments", || {
        std::fs::read_to_string(state.join("argv.log")).is_ok_and(|text| text == given)
            && state.join("ready").exists()
    })
    .await;
    match program {
        "opencode" => message.unwrap_or_default(),
        _ => given,
    }
}

/// An agent of `engine` that was given the task and whose owner then said `said`.
async fn working_agent(rig: &mut Rig, engine: &str, said: &str) -> (String, Yard) {
    let extra = json!({"agent": engine, "first_prompt": TASK});
    let id = id_of(&rig.scratch(extra).await);
    let yard = rig.yard(&id).await;
    talk(rig, &id, &yard.launch(), said, "2026-01-02T10:00:00Z").await;
    (id, yard)
}

fn name_of(engine: &str) -> &'static str {
    match engine {
        "claude" => "Claude Code",
        "codex" => "Codex",
        _ => "OpenCode",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_of_six_directions_starts_the_other_with_the_history() {
    let engines = ["claude", "codex", "opencode"];
    for from in engines {
        for to in engines.into_iter().filter(|&to| to != from) {
            let mut rig = engines_rig().await;
            let said = format!("remember the {from} token");
            let (id, yard) = working_agent(&mut rig, from, &said).await;
            let old = *yard.pid.lock().unwrap();
            let before = rig.session(&id).await;
            // The next program says so when the one before it still runs.
            std::fs::write(folder(&before).join(".switchyard/left"), old.to_string()).unwrap();
            let plan = json!({"groups": [{"id": "g", "title": "G", "goals": [{"id": "o",
                "title": "O", "steps": [{"id": "s", "title": "Raise the limit",
                "state": "running"}]}]}]});
            rig.ok("plan.report", json!({"session_id": id, "plan": plan}))
                .await;

            let answer = switch(&mut rig, &id, to, json!({"remark": "use staging"})).await;
            assert_eq!(answer["switching"]["to"], to, "{answer}");
            let launch = yard.start_number(2).await;
            let session = switched(&mut rig, &id, to).await;

            assert!(launch.argv[0].ends_with(&format!("/{to}")), "{launch:?}");
            let given = received(&session, &launch).await;
            let takes_over = format!("You continue the work of {}", name_of(from));
            let path = format!(".switchyard/handover-{id}.md");
            for part in [
                takes_over.as_str(),
                "use staging",
                TASK,
                "[running] Raise the limit",
                "on branch main",
                said.as_str(),
                path.as_str(),
            ] {
                assert!(given.contains(part), "{from}>{to} {part:?}: {given}");
            }
            assert!(history(&session).contains(&said), "{from}>{to}");
            assert!(!folder(&session).join(".switchyard/not-alone").exists());
            assert_eq!(session["engines"][0]["agent"], from, "{session}");
            assert_eq!(session["engines"][1]["agent"], to, "{session}");
            assert!(session["engines"][0]["paused_at"].is_string(), "{session}");
            assert_eq!(session["state"], "running", "{from}>{to}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn there_and_back_resumes_the_old_conversation_with_only_what_is_new() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "said before the pause").await;
    let first = rig.session(&id).await["conversation_id"].clone();

    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "said to the second engine", &now()).await;

    switch(&mut rig, &id, "claude", json!({})).await;
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;

    assert_eq!(session["conversation_id"], first);
    let first = first.as_str().unwrap();
    assert!(
        launch
            .argv
            .windows(2)
            .any(|pair| pair[0] == "--resume" && pair[1] == first),
        "{launch:?}"
    );
    let given = received(&session, &launch).await;
    assert!(given.contains("You were here before"), "{given}");
    assert!(given.contains("said to the second engine"), "{given}");
    assert!(!given.contains("said before the pause"), "{given}");
    assert!(!given.contains(TASK), "{given}");
    assert_eq!(session["engines"][0]["agent"], "claude", "{session}");
    assert_eq!(session["engines"][1]["agent"], "codex", "{session}");
    assert!(session["engines"][0].get("conversation_id").is_none());
    assert!(session["engines"][1]["paused_at"].is_string(), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_is_gone_is_replaced_and_the_owner_is_told() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "said at first").await;
    let first = rig.session(&id).await["conversation_id"].clone();
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    let file = format!("fake/{}.jsonl", first.as_str().unwrap());
    std::fs::remove_file(rig.conversation_files().join(file)).unwrap();

    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let extra = json!({"accept_gaps": true, "when": "now"});
    switch(&mut rig, &id, "claude", extra).await;
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;

    assert_ne!(session["conversation_id"], first);
    assert!(!launch.argv.contains(&"--resume".to_string()), "{launch:?}");
    let given = received(&session, &launch).await;
    assert!(given.contains(TASK), "the full handover: {given}");
    let said = common::direct::notices(&mut listener, "waiting_on_you", 1).await;
    assert!(said.iter().any(|body| body.contains("is gone")), "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_whose_engine_does_not_stop_is_not_switched() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let before = rig.session(&id).await;
    yard.ignore_core();

    switch(&mut rig, &id, "codex", json!({})).await;
    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["data"]["why"], "busy", "a second switch: {error}");

    let session = rig
        .wait_for(&id, "given up", |s| s.get("switching").is_none())
        .await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["state"], before["state"], "{session}");
    assert!(session.get("engines").is_none(), "{session}");
    assert_eq!(yard.starts(), 1, "nothing was started");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gap_is_asked_about_and_accept_goes_on() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();

    switch(&mut rig, &id, "codex", json!({})).await;
    let session = asks(&mut rig, &id).await;
    assert_eq!(session["switching"]["to"], "codex", "{session}");
    let gaps = session["switching"]["gaps"].as_array().unwrap();
    assert!(
        gaps[0].as_str().unwrap().contains("Claude Code"),
        "{session}"
    );
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
    assert_eq!(yard.ended().await, "restart", "the old engine is stopped");
    assert_eq!(yard.starts(), 1, "nothing else is started");

    switch(&mut rig, &id, "codex", json!({"accept_gaps": true})).await;
    let session = switched(&mut rig, &id, "codex").await;
    let yard = rig.yard(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
}

/// What a cancelled switch leaves behind.
fn assert_left_with_continue(session: &Value) {
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert!(session.get("engines").is_none(), "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_leaves_the_old_engine_stopped_with_continue() {
    let mut rig = engines_rig().await;
    // OpenCode's conversation takes a while to read: claude was here before it.
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let call = json!({"id": id});
    let refused = from_an_agent(&*engine, "sessions.switch_cancel", call)
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");

    // While it waits for the owner's word on a gap.
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    switch(&mut rig, &id, "codex", json!({})).await;
    asks(&mut rig, &id).await;
    let session = rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    assert_left_with_continue(&session);
    assert_eq!(yard.ended().await, "restart");

    // It stays stopped until Continue, which gives the old engine back.
    rig.stop_core().await;
    rig.start_core().await;
    let app = rig.app("app", Some(&id)).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(app.wanted().is_empty(), "nothing brings it back");
    app.quit();
    drop(app);
    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    assert!(yard.launch().argv.contains(&"--resume".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_that_is_cancelled_while_it_reads_ends_there() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "opencode", "hello").await;
    std::fs::write(rig.root.join("reading-takes"), "2").unwrap();

    switch(&mut rig, &id, "codex", json!({})).await;
    rig.wait_for(&id, "reading", |s| s["switching"]["phase"] == "reading")
        .await;
    rig.ok("sessions.switch_cancel", json!({"id": id})).await;

    let session = rig
        .wait_for(&id, "given up", |s| s.get("switching").is_none())
        .await;
    assert_eq!(session["agent"], "opencode", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
    assert_eq!(yard.ended().await, "restart");
    assert_eq!(yard.starts(), 1, "nothing is started");
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_of_an_engine_that_never_started_gives_the_handover_again() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "remember me").await;
    std::fs::write(rig.root.join("codex-fails"), "").unwrap();
    switch(&mut rig, &id, "codex", json!({})).await;
    let session = rig
        .wait_for(&id, "failed", |s| s["state"] == "failed")
        .await;
    assert_eq!(session["agent"], "codex", "{session}");
    drop(yard);

    std::fs::remove_file(rig.root.join("codex-fails")).unwrap();
    rig.ok("sessions.retry", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
    assert!(given.contains("remember me"), "{given}");

    // Start over makes it anew.
    yard.close_terminal();
    yard.ended().await;
    rig.stop_core().await;
    let store = rig.store();
    let mut stored = store.get_session(&id).unwrap().unwrap();
    stored.state = SessionState::Failed;
    store.upsert_session(&stored).unwrap();
    drop(store);
    std::fs::remove_file(folder(&session).join(format!(".switchyard/handover-{id}.md"))).unwrap();
    rig.start_core().await;

    rig.ok("sessions.retry", json!({"id": id, "start_over": true}))
        .await;
    let yard = rig.yard(&id).await;
    let session = rig.session(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
    assert!(history(&session).contains("remember me"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_way_back_gives_the_handover_without_a_message() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "done with all", &now()).await;

    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .switch_back_for_test(&id, switchyard_proto::AgentKind::Claude)
        .await
        .unwrap();
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;

    let told = launch
        .argv
        .windows(2)
        .find(|pair| pair[0] == "--append-system-prompt")
        .map(|pair| pair[1].clone())
        .unwrap_or_default();
    assert!(told.contains("You continue the work of Codex"), "{told}");
    assert!(told.contains("done with all"), "{told}");
    assert!(!launch.argv.contains(&"--".to_string()), "no first message");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "question", "{session}");

    // Every later start of this engine says it again.
    let (yard, _) = brought_back(&mut rig, &id, yard, None).await;
    let argv = yard.launch().argv;
    assert!(argv.iter().any(|a| a.contains("done with all")), "{argv:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_switch_is_said_among_the_capabilities() {
    let mut rig = engines_rig().await;
    let pong = rig.ok("system.ping", Value::Null).await;
    let capabilities = pong["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("engine_switch")), "{pong}");
}

// ---- a switch that is interrupted ----

/// Stops Core, changes the stored session, and starts Core again.
async fn restart_with(rig: &mut Rig, id: &str, change: impl FnOnce(&mut Session)) {
    rig.stop_core().await;
    let store = rig.store();
    let mut session = store.get_session(id).unwrap().unwrap();
    change(&mut session);
    store.upsert_session(&session).unwrap();
    drop(store);
    rig.start_core().await;
}

fn under_way(to: AgentKind, phase: SwitchPhase) -> Switching {
    Switching {
        to,
        phase,
        gaps: Vec::new(),
        by_itself: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_of_core_after_the_record_changed_gives_the_handover_to_the_new_engine() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "remember me").await;
    // No terminal waits for the new engine.
    yard.close_terminal();
    yard.ended().await;
    switch(&mut rig, &id, "codex", json!({})).await;
    let session = switched(&mut rig, &id, "codex").await;

    restart_with(&mut rig, &id, |s| {
        s.switching = Some(under_way(AgentKind::Codex, SwitchPhase::Starting));
    })
    .await;

    let after = rig.session(&id).await;
    assert!(after.get("switching").is_none(), "{after}");
    let yard = rig.yard(&id).await;
    assert!(yard.launch().argv[0].ends_with("/codex"));
    let given = received(&session, &yard.launch()).await;
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_before_the_record_changed_does_not_give_the_handover_to_the_old_engine() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    yard.close_terminal();
    yard.ended().await;
    rig.stop_core().await;
    // The message was kept for the new engine; the record did not change yet.
    let run = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    let mut record: Value = serde_json::from_slice(&std::fs::read(&run).unwrap()).unwrap();
    record["carried"] = json!({"pending": {
        "agent": "codex", "quiet": false, "remarks": [], "accepted": [],
        "text": "You continue the work of Claude Code. HANDED",
    }});
    std::fs::write(&run, record.to_string()).unwrap();
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.switching = Some(under_way(AgentKind::Codex, SwitchPhase::Reading));
    store.upsert_session(&session).unwrap();
    drop(store);
    rig.start_core().await;

    let after = rig.session(&id).await;
    assert_left_with_continue(&after);
    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    assert!(yard.launch().argv[0].ends_with("/claude"));
    assert!(
        !yard.launch().argv.iter().any(|a| a.contains("HANDED")),
        "{:?}",
        yard.launch().argv
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn finish_during_a_switch_ends_it() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "opencode", "hello").await;
    std::fs::write(rig.root.join("reading-takes"), "2").unwrap();
    switch(&mut rig, &id, "codex", json!({})).await;
    rig.wait_for(&id, "reading", |s| s["switching"]["phase"] == "reading")
        .await;

    rig.ok("sessions.finish", json!({"id": id})).await;

    let session = rig.session(&id).await;
    assert_eq!(session["state"], "done", "{session}");
    assert_eq!(session["agent"], "opencode", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert_eq!(yard.starts(), 1, "nothing is started");
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_the_agent_removes_its_history_file_only() {
    let mut rig = engines_rig().await;
    let work = rig.root.join("home/work");
    std::fs::create_dir_all(&work).unwrap();
    let session = rig
        .create(json!({"kind": "folder", "path": work}), json!({}))
        .await;
    let id = id_of(&session);
    let yard = rig.yard(&id).await;
    talk(
        &mut rig,
        &id,
        &yard.launch(),
        "hello",
        "2026-01-02T10:00:00Z",
    )
    .await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    let own = work.join(format!(".switchyard/handover-{id}.md"));
    let other = work.join(".switchyard/handover-another.md");
    assert!(own.exists());
    std::fs::write(&other, "theirs").unwrap();

    rig.ok("sessions.finish", json!({"id": id})).await;
    assert!(own.exists(), "finishing keeps it");
    let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(removed["removed"], json!([id]), "{removed}");

    assert!(!own.exists());
    assert!(other.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn after_graduating_a_paused_engine_starts_anew_with_the_move_and_the_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "said at first").await;
    let first = rig.session(&id).await["conversation_id"].clone();
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;

    let destination = rig.root.join("home/moved");
    let session = rig
        .ok(
            "sessions.graduate",
            json!({"id": id, "destination": destination}),
        )
        .await;
    let claude = &session["engines"][0];
    assert!(claude.get("conversation_id").is_none(), "{session}");
    assert!(claude.get("agent_started").is_none(), "{session}");
    assert_eq!(claude["earlier_conversations"], json!([first]), "{session}");
    yard.close_terminal();
    yard.ended().await;

    switch(&mut rig, &id, "claude", json!({"when": "now"})).await;
    let session = switched(&mut rig, &id, "claude").await;
    let yard = rig.yard(&id).await;
    assert!(!yard.launch().argv.contains(&"--resume".to_string()));
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("This folder moved to "), "{given}");
    assert!(given.contains(TASK), "{given}");
    assert!(given.contains("said at first"), "{given}");
}

// ---- nothing that was said is lost ----

/// Claude Code, then Codex which worked, then back to Claude Code, which has not had a turn yet.
async fn untaken_way_back(rig: &mut Rig) -> (String, Yard) {
    let (id, yard) = working_agent(rig, "claude", "the first hour").await;
    switch(rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(rig, &id, "codex").await;
    talk(rig, &id, &launch, "what codex did", &now()).await;
    switch(rig, &id, "claude", json!({})).await;
    yard.start_number(3).await;
    switched(rig, &id, "claude").await;
    (id, yard)
}

/// Closes the terminal, has the owner or a caller bring the agent back, and gives what the engine
/// got then.
async fn brought_back(rig: &mut Rig, id: &str, yard: Yard, text: Option<&str>) -> (Yard, String) {
    yard.close_terminal();
    yard.ended().await;
    match text {
        // An idle agent needs no Continue: its terminal asks for it again.
        None => {
            if rig.session(id).await["waiting_reason"] == "interrupted" {
                rig.ok("sessions.continue", json!({"id": id})).await;
            }
        }
        Some(text) => {
            let engine = rig.core.as_ref().unwrap().engine.clone();
            engine.continue_with_for_test(id, text).await.unwrap();
        }
    }
    let yard = rig.yard(id).await;
    let session = rig.session(id).await;
    let given = received(&session, &yard.launch()).await;
    (yard, given)
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_on_an_untaken_way_back_gives_the_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;

    let (yard, given) = brought_back(&mut rig, &id, yard, None).await;

    assert!(yard.launch().argv.contains(&"--resume".to_string()));
    assert!(given.contains("You were here before"), "{given}");
    assert!(given.contains("what codex did"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_callers_text_joins_an_untaken_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;

    let text = Some("look at the review");
    let (_yard, given) = brought_back(&mut rig, &id, yard, text).await;

    assert!(given.contains("You were here before"), "{given}");
    assert!(given.contains("look at the review"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untaken_handover_does_not_move_what_the_engine_was_told() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    yard.start_number(4).await;
    switched(&mut rig, &id, "codex").await;

    switch(&mut rig, &id, "claude", json!({"when": "now"})).await;
    let launch = yard.start_number(5).await;
    let session = switched(&mut rig, &id, "claude").await;

    let given = received(&session, &launch).await;
    assert!(given.contains("what codex did"), "{given}");
    assert!(session["engines"][1]["told_until"].is_string(), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn earlier_remarks_and_undelivered_messages_are_in_every_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({"remark": "keep the API"})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    // Codex never takes this one.
    rig.ok("sessions.finish", json!({"id": id})).await;
    yard.ended().await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let text = "and bump the version";
    engine.continue_with_for_test(&id, text).await.unwrap();
    let yard = rig.yard(&id).await;

    let extra = json!({"remark": "be brief", "when": "now"});
    switch(&mut rig, &id, "claude", extra).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "claude").await;

    let given = received(&session, &launch).await;
    let order = [
        "be brief",
        "Earlier remarks of the owner, oldest first:",
        "keep the API",
        "A message of the owner that was not delivered:",
        "and bump the version",
    ];
    let places: Vec<usize> = order
        .iter()
        .map(|part| {
            given
                .find(part)
                .unwrap_or_else(|| panic!("{part}: {given}"))
        })
        .collect();
    assert!(places.windows(2).all(|p| p[0] < p[1]), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_anyway_from_asks_goes_on_with_the_first_remark() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    switch(&mut rig, &id, "codex", json!({"remark": "use staging"})).await;
    asks(&mut rig, &id).await;
    assert_eq!(yard.ended().await, "restart");

    switch(&mut rig, &id, "codex", json!({"accept_gaps": true})).await;
    let session = switched(&mut rig, &id, "codex").await;

    let yard = rig.yard(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("use staging"), "{given}");
    assert!(given.contains("The owner switched this agent to you"));

    // Accepted gaps are not asked about again.
    switch(&mut rig, &id, "claude", json!({"when": "now"})).await;
    let session = rig
        .wait_for(&id, "back or asked", |s| {
            s.get("switching").is_none() || s["switching"]["phase"] == "asks"
        })
        .await;
    assert_eq!(session["agent"], "claude", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_old_one_is_gone_before_the_new_one_starts() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let session = rig.session(&id).await;
    let conversation = session["conversation_id"].as_str().unwrap();
    let log = rig
        .conversation_files()
        .join(format!("fake/{conversation}.jsonl"));
    let last = json!({"type": "user", "timestamp": "2026-01-02T11:00:00Z",
                      "message": {"role": "user", "content": "written while stopping"}});
    let slow = format!("echo '{last}' >> '{}'\n", log.display());
    let state = folder(&session).join(".switchyard");
    std::fs::write(state.join("slow-end"), slow).unwrap();
    let old = *yard.pid.lock().unwrap();
    std::fs::write(state.join("left"), old.to_string()).unwrap();

    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    received(&session, &launch).await;

    assert!(!state.join("not-alone").exists());
    assert!(history(&session).contains("written while stopping"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_brought_back_after_finish_still_gets_its_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    yard.ended().await;

    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .continue_with_for_test(&id, "once more")
        .await
        .unwrap();

    let yard = rig.yard(&id).await;
    let session = rig.session(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("what codex did"), "{given}");
    assert!(given.contains("once more"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn graduating_puts_the_move_before_an_untaken_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "said at first").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;

    let destination = rig.root.join("home/moved");
    let session = rig
        .ok(
            "sessions.graduate",
            json!({"id": id, "destination": destination}),
        )
        .await;
    yard.ended().await;
    let yard = rig.yard(&id).await;

    let given = received(&session, &yard.launch()).await;
    let takes_over = "You continue the work of Claude Code in this folder.";
    assert!(
        given.contains(&format!("{takes_over} This folder moved to ")),
        "{given}"
    );
    assert_named_history_is_there(&given, &id);
}

#[tokio::test(flavor = "multi_thread")]
async fn opencode_coming_back_keeps_its_handover_when_nothing_is_said_of_the_message() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "opencode", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "what codex did", &now()).await;
    switch(&mut rig, &id, "opencode", json!({})).await;
    yard.start_number(3).await;
    switched(&mut rig, &id, "opencode").await;

    let (_yard, given) = brought_back(&mut rig, &id, yard, None).await;

    assert!(given.contains("You were here before"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn finish_ends_a_switch_that_asks() {
    let mut rig = engines_rig().await;
    let (id, _yard) = working_agent(&mut rig, "claude", "hello").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    switch(&mut rig, &id, "codex", json!({})).await;
    asks(&mut rig, &id).await;

    rig.ok("sessions.finish", json!({"id": id})).await;

    let session = rig.session(&id).await;
    assert_eq!(session["state"], "done", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
}

// ---- the clean cutoff ----

/// Moves Core's clock.
fn later(rig: &Rig, seconds: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(seconds, std::sync::atomic::Ordering::SeqCst);
}

async fn app_client(rig: &Rig) -> common::Client {
    let mut app = common::Client::connect(&rig.cfg.socket_path).await;
    app.call(1, "events.subscribe", Value::Null).await;
    app.call(2, "terminals.register", json!({"client_id": "app"}))
        .await;
    app
}

async fn next_typed(app: &mut common::Client) -> Value {
    loop {
        let line = app.recv_forever().await.expect("Core");
        if line["params"]["type"] == "terminal_type" {
            return line["params"]["data"].clone();
        }
    }
}

/// The next `terminal_type` of this `reason`.
async fn typed(app: &mut common::Client, reason: &str) -> Value {
    let wait = Duration::from_secs(20);
    let told = tokio::time::timeout(wait, next_typed(app))
        .await
        .unwrap_or_else(|_| panic!("no {reason}"));
    assert_eq!(told["reason"], reason, "{told}");
    told
}

async fn nothing_typed(app: &mut common::Client) {
    let wait = Duration::from_millis(700);
    let typed = tokio::time::timeout(wait, next_typed(app)).await;
    assert!(typed.is_err(), "{typed:?}");
}

async fn answer(rig: &mut Rig, told: &Value, reason: Option<&str>) {
    let params = json!({"type_id": told["type_id"], "typed": reason.is_none(), "reason": reason});
    rig.ok("terminals.typed", params).await;
}

/// Reads the notices of the owner until `body` is one of them, and a little longer.
async fn notices_until(listener: &mut common::Client, body: &str) -> Vec<String> {
    let mut said = Vec::new();
    while !said.iter().any(|one| one == body) {
        let more = common::direct::notices(listener, "waiting_on_you", 1).await;
        assert!(!more.is_empty(), "never said {body}: {said:?}");
        said.extend(more);
    }
    said
}

/// The app says that the owner's text is at the prompt. Waits until Core has taken that in, so that
/// moving its clock afterwards counts.
async fn text_at_the_prompt(rig: &mut Rig, id: &str, told: &Value) {
    not_typed(rig, id, told, "owner_input").await;
}

/// The same for any reason that the app is asked again after. The answer is taken when the next
/// time to ask is set; the clock must not be moved before.
async fn not_typed(rig: &mut Rig, id: &str, told: &Value, reason: &str) {
    answer(rig, told, Some(reason)).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    common::direct::until("the next look", || {
        let ahead = rig
            .cfg
            .clock_ahead
            .load(std::sync::atomic::Ordering::SeqCst);
        let now = chrono::Utc::now() + chrono::TimeDelta::seconds(ahead);
        engine
            .looks_again_at_for_test(id)
            .is_some_and(|at| at > now)
    })
    .await;
}

/// A Claude agent in the middle of a turn, in a terminal of the app.
async fn hosted_in_turn(rig: &mut Rig) -> (String, common::Client, Yard) {
    let app = app_client(rig).await;
    let extra = json!({"agent": "claude", "first_prompt": TASK});
    let id = id_of(&rig.scratch(extra).await);
    let yard = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    talk(rig, &id, &yard.launch(), "hello", "2026-01-02T10:00:00Z").await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    (id, app, yard)
}

/// The same in a terminal that no app has.
async fn own_terminal_in_turn(rig: &mut Rig) -> (String, Yard) {
    let (id, yard) = working_agent(rig, "claude", "hello").await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    (id, yard)
}

async fn switch_when_finished(rig: &mut Rig, id: &str) -> Value {
    let session = switch(rig, id, "codex", json!({"when": "finished"})).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
    assert_eq!(session["switching"]["to"], "codex", "{session}");
    session
}

/// The turn ends by itself, and long enough ago to count.
async fn turn_ends(rig: &mut Rig, id: &str) {
    rig.event(id, "Stop", json!({})).await;
    later(rig, 6);
}

async fn still_waiting(rig: &mut Rig, id: &str, yard: &Yard) {
    tokio::time::sleep(Duration::from_millis(700)).await;
    let session = rig.session(id).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(yard.starts(), 1, "nothing was stopped");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_working_engine_is_told_once_and_then_waited_for() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;

    let told = typed(&mut app, "wind_down").await;
    let words = "Finish the task you are on and start no new one. Wait for commands you left \
                 running in the background, or say that they still run. Then stop, and say what \
                 is done, what is left and what to know for going on. Codex takes over from you.";
    assert_eq!(told["steps"], json!([{"paste": words}, {"key": "enter"}]));
    assert_eq!(told["client_id"], "app");
    assert!(told["submitted_at"].is_string(), "{told}");
    answer(&mut rig, &told, None).await;

    later(&rig, 3600);
    nothing_typed(&mut app).await;
    still_waiting(&mut rig, &id, &yard).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_switch_comes_with_the_end_of_the_turn_and_its_last_words_are_handed_over() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;

    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    let closing = json!({"type": "assistant", "message": {"role": "assistant",
        "content": [{"type": "text", "text": "Done A; left B."}]}});
    let mut log = std::fs::File::options()
        .append(true)
        .open(rig.conversation_files().join(file))
        .unwrap();
    std::io::Write::write_all(&mut log, line(&now(), closing).as_bytes()).unwrap();
    turn_ends(&mut rig, &id).await;

    let check = typed(&mut app, "check_empty").await;
    assert_eq!(check["steps"], json!([]));
    assert_eq!(yard.starts(), 1, "not before the app answered");
    answer(&mut rig, &check, None).await;

    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(
        given.contains("finished its task before the switch"),
        "{given}"
    );
    assert!(given.contains("Done A; left B."), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_subagent_of_claude_is_waited_for() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    let sub = json!({"agent_id": "a1", "agent_type": "explore"});
    rig.event(&id, "SubagentStart", sub.clone()).await;
    turn_ends(&mut rig, &id).await;

    // Also one that was asked for after the turn.
    switch_when_finished(&mut rig, &id).await;
    still_waiting(&mut rig, &id, &yard).await;

    rig.event(&id, "SubagentStop", sub).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_subagent_end_holds_for_ten_minutes_at_most() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "SubagentStart", json!({"agent_id": "a1"}))
        .await;
    turn_ends(&mut rig, &id).await;

    later(&rig, 9 * 60);
    still_waiting(&mut rig, &id, &yard).await;
    later(&rig, 61);
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_question_is_waited_for() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    let asked = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    rig.event(&id, "PermissionRequest", asked.clone()).await;
    switch_when_finished(&mut rig, &id).await;

    // What is typed now would answer the question.
    nothing_typed(&mut app).await;
    later(&rig, 3600);
    still_waiting(&mut rig, &id, &yard).await;

    rig.event(&id, "PostToolUse", asked).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_known_only_from_a_notice_is_an_open_question() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let yard = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    talk(&mut rig, &id, &yard.launch(), "hello", &now()).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let notice = json!({"notification_type": "permission_prompt"});
    rig.event(&id, "Notification", notice).await;
    let asking = rig.session(&id).await;
    assert_eq!(asking["waiting_reason"], "terminal", "{asking}");
    assert!(asking.get("question").is_none(), "{asking}");
    switch(&mut rig, &id, "claude", json!({"when": "finished"})).await;
    nothing_typed(&mut app).await;

    // Also its own limit, which Codex tells in its log, does not close the dialog.
    later(&rig, 6 * 60);
    let at = chrono::Utc::now() + chrono::TimeDelta::seconds(6 * 60);
    let end = json!({"type": "event_msg", "payload": {"type": "task_complete",
        "error": {"codex_error_info": "usage_limit_exceeded"}}});
    let conversation = asking["conversation_id"].as_str().unwrap();
    let log = rig.cfg.home.join(format!(
        ".codex/sessions/2026/01/02/rollout-2026-01-02T03-04-05-{conversation}.jsonl"
    ));
    let mut log = std::fs::File::options().append(true).open(log).unwrap();
    let end = line(&at.to_rfc3339(), end);
    std::io::Write::write_all(&mut log, end.as_bytes()).unwrap();
    rig.wait_for(&id, "stopped for the limit", |s| {
        s.get("limit_stop").is_some()
    })
    .await;
    nothing_typed(&mut app).await;
    assert_eq!(rig.session(&id).await["switching"]["phase"], "finishing");
    assert_eq!(yard.starts(), 1, "nothing was stopped");

    turn_ends(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_now_and_stay_end_the_waiting() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    let extra = json!({"when": "finished", "remark": "mind the tests"});
    switch(&mut rig, &id, "codex", extra).await;
    let session = switch(&mut rig, &id, "opencode", json!({"when": "finished"})).await;
    assert_eq!(session["switching"]["to"], "opencode", "{session}");
    switch(&mut rig, &id, "codex", json!({"when": "finished"})).await;

    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(given.contains("mind the tests"), "{given}");
    assert!(given.contains("in the middle of its turn"), "{given}");

    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let before = rig.session(&id).await;
    let after = rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    assert!(after.get("switching").is_none(), "{after}");
    assert_eq!(after["state"], before["state"], "{after}");
    turn_ends(&mut rig, &id).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(rig.session(&id).await["agent"], "claude");
    assert_eq!(yard.starts(), 1, "it goes on undisturbed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_meanwhile_switches_at_once() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "SubagentStart", json!({"agent_id": "a1"}))
        .await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;

    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(
        given.contains("stopped at the limit of its plan"),
        "{given}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unsent_text_holds_the_telling_back() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    text_at_the_prompt(&mut rig, &id, &told).await;
    nothing_typed(&mut app).await;

    later(&rig, 31);
    let told = typed(&mut app, "wind_down").await;
    text_at_the_prompt(&mut rig, &id, &told).await;

    // The switch waits for the text too.
    turn_ends(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;
    nothing_typed(&mut app).await;
    still_waiting(&mut rig, &id, &yard).await;

    later(&rig, 31);
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_does_not_answer_is_not_asked_to_tell_again() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    later(&rig, 31);
    nothing_typed(&mut app).await;
    let late = json!({"type_id": told["type_id"], "typed": true});
    let answered = rig.client.call(1, "terminals.typed", late).await;
    assert!(answered.get("error").is_some(), "{answered}");

    // No answer to the question about the prompt line counts as text.
    turn_ends(&mut rig, &id).await;
    typed(&mut app, "check_empty").await;
    later(&rig, 31);
    nothing_typed(&mut app).await;
    still_waiting(&mut rig, &id, &yard).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_in_the_owners_own_terminal_is_not_told_but_waited_for() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    nothing_typed(&mut app).await;
    still_waiting(&mut rig, &id, &yard).await;

    turn_ends(&mut rig, &id).await;
    switched(&mut rig, &id, "codex").await;
    nothing_typed(&mut app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn finish_and_quit_work_while_it_waits() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "done", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert_eq!(yard.starts(), 1);

    let (id, app, yard) = hosted_in_turn(&mut rig).await;
    drop(app);
    let app = rig.app("quitting", None).await;
    switch_when_finished(&mut rig, &id).await;
    app.quit();
    yard.ended().await;
    let session = rig
        .wait_for(&id, "no switch", |s| s.get("switching").is_none())
        .await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_during_a_waiting_switch_ends_it() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.ok("sessions.discard", json!({"id": id})).await;
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "done", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(removed["removed"], json!([id]), "{removed}");
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_check_empty_counts_nothing_and_raises_no_notice() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;

    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;
    let said = common::direct::notices(&mut listener, "limit_waits", 0).await;
    assert!(said.is_empty(), "{said:?}");
    let session = rig.session(&id).await;
    assert_eq!(session["limit_stop"]["continued"].as_u64().unwrap_or(0), 0);
    still_waiting(&mut rig, &id, &yard).await;

    later(&rig, 31);
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
    let said = common::direct::notices(&mut listener, "limit_continued", 0).await;
    assert!(said.is_empty(), "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_stay_it_does_not_go_back_at_the_next_tick() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .switch_back_for_test(&id, AgentKind::Claude)
        .await
        .unwrap();
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;
    assert_eq!(session["engines"][0]["by_itself"], true, "{session}");
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;

    // A switch by itself only waits while the setting wants it.
    on_limit(&mut rig, &["codex", "claude"]).await;
    engine
        .finish_then_switch_for_test(&id, AgentKind::Codex)
        .unwrap();
    let after = rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    assert!(after.get("switching").is_none(), "{after}");
    assert!(after["engines"][0].get("by_itself").is_none(), "{after}");
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 6);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(rig.session(&id).await["agent"], "claude");
    assert_eq!(yard.starts(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_of_core_it_goes_on_waiting_and_does_not_tell_again() {
    let mut rig = engines_rig().await;
    // The stand-in for `yard run` does not come back to be adopted.
    rig.cfg.adopt_window = Duration::from_secs(600);
    rig.stop_core().await;
    rig.start_core().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    rig.event(&id, "SubagentStart", json!({"agent_id": "a1"}))
        .await;

    rig.stop_core().await;
    rig.start_core().await;
    let mut app = app_client(&rig).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let session = rig.session(&id).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
    nothing_typed(&mut app).await;

    // The count of the subagents is not sure any more.
    turn_ends(&mut rig, &id).await;
    // What the app needs to look at the prompt line is still known.
    let check = typed(&mut app, "check_empty").await;
    assert!(check["submitted_at"].is_string(), "{check}");
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commits_are_counted_from_the_base_branch_of_the_agent() {
    let mut rig = engines_rig().await;
    let work = rig.root.join("home/repo");
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&work)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    };
    let commit = |name: &str| git(&["commit", "-q", "--allow-empty", "-m", name]);
    git(&["init", "-q", "-b", "main"]);
    commit("one");
    git(&["switch", "-q", "-c", "dev"]);
    commit("two");
    commit("three");
    git(&["switch", "-q", "-c", "feature"]);
    commit("four");
    let session = rig
        .create(json!({"kind": "folder", "path": work}), json!({}))
        .await;
    let id = id_of(&session);
    restart_with(&mut rig, &id, |s| s.base_branch = Some("dev".into())).await;
    let yard = rig.yard(&id).await;
    talk(&mut rig, &id, &yard.launch(), "hi", "2026-01-02T10:00:00Z").await;

    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(given.contains("with 1 commits since the base."), "{given}");
}

// ---- also over a restart of Core ----

/// The history file that the text names is on disk.
fn assert_named_history_is_there(text: &str, id: &str) {
    let name = format!("handover-{id}.md");
    let named = text
        .split("The whole history is in ")
        .nth(1)
        .and_then(|rest| rest.split(&name).next())
        .unwrap_or_else(|| panic!("no history is named: {text}"));
    let file = Path::new(named).join(&name);
    assert!(file.exists(), "{} is not there: {text}", file.display());
}

async fn restart(rig: &mut Rig) {
    rig.stop_core().await;
    rig.start_core().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_agent_keeps_its_handover_over_a_restart() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    yard.ended().await;
    restart(&mut rig).await;

    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .continue_with_for_test(&id, "once more")
        .await
        .unwrap();

    let yard = rig.yard(&id).await;
    let session = rig.session(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("what codex did"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_start_gives_the_handover_on_retry_after_a_restart() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "remember me").await;
    let fails = rig.root.join("codex-fails");
    std::fs::write(&fails, "").unwrap();
    switch(&mut rig, &id, "codex", json!({"remark": "use staging"})).await;
    rig.wait_for(&id, "failed", |s| s["state"] == "failed")
        .await;
    yard.ended().await;
    std::fs::remove_file(&fails).unwrap();
    restart(&mut rig).await;

    rig.ok("sessions.retry", json!({"id": id})).await;

    let yard = rig.yard(&id).await;
    let session = rig.session(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("remember me"), "{given}");
    assert!(given.contains("use staging"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_sends_its_prompt_once_the_note_was_heard() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "done with all", &now()).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .switch_back_for_test(&id, AgentKind::Claude)
        .await
        .unwrap();
    let launch = yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;
    // The owner gives work.
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;

    let (yard, given) = brought_back(&mut rig, &id, yard, None).await;

    assert!(given.contains("You were interrupted."), "{given}");
    let argv = yard.launch().argv;
    let note = argv.iter().find(|a| a.contains("done with all")).unwrap();
    assert!(!note.contains("nothing is left to do"), "{note}");
}

#[tokio::test(flavor = "multi_thread")]
async fn words_joined_to_a_handover_are_in_later_ones_once_taken() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    let text = Some("look at the review");
    let (yard, _) = brought_back(&mut rig, &id, yard, text).await;
    let launch = yard.launch();
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 6);

    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;

    let given = received(&session, &launch).await;
    assert!(given.contains("look at the review"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn graduating_keeps_the_words_joined_to_a_handover() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    let text = Some("look at the review");
    let (yard, _) = brought_back(&mut rig, &id, yard, text).await;

    let destination = rig.root.join("home/moved");
    rig.ok(
        "sessions.graduate",
        json!({"id": id, "destination": destination}),
    )
    .await;
    yard.ended().await;

    let yard = rig.yard(&id).await;
    let session = rig.session(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("look at the review"), "{given}");
    assert_named_history_is_there(&given, &id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_task_dropped_while_core_stops_changes_nothing() {
    let mut rig = engines_rig().await;
    let (id, _yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    switched(&mut rig, &id, "codex").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let task = engine
        .claim_for_test(&id, AgentKind::Codex, SwitchPhase::Starting)
        .unwrap();
    rig.stop_core().await;

    drop(task);

    let session = rig.store().get_session(&id).unwrap().unwrap();
    assert_eq!(session.state, SessionState::Running);
    assert!(session.switching.is_some(), "left for the next start");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_task_that_dies_leaves_no_switch_behind() {
    let mut rig = engines_rig().await;
    let (id, _yard) = working_agent(&mut rig, "claude", "hello").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();

    let task = engine
        .claim_for_test(&id, AgentKind::Codex, SwitchPhase::Reading)
        .unwrap();
    drop(task);
    assert_left_with_continue(&rig.session(&id).await);

    let task = engine
        .claim_for_test(&id, AgentKind::Claude, SwitchPhase::Starting)
        .unwrap();
    drop(task);
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "failed", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_before_the_stop_stops_nothing() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let before = rig.session(&id).await;
    std::fs::write(rig.root.join("codex-slow"), "").unwrap();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let session = id.clone();
    let switching = tokio::spawn(async move {
        engine
            .switch_back_for_test(&session, AgentKind::Codex)
            .await
    });
    rig.wait_for(&id, "checking", |s| s.get("switching").is_some())
        .await;

    rig.ok("sessions.switch_cancel", json!({"id": id})).await;

    assert!(switching.await.unwrap().is_err());
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["state"], before["state"], "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert!(yard.is_live());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_old_engine_says_as_it_stops_is_no_gap() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let first = rig.yard(&id).await;
    first.close_terminal();
    first.ended().await;
    let an_hour_ago = chrono::Utc::now() - chrono::TimeDelta::hours(1);
    restart_with(&mut rig, &id, |s| {
        s.conversation_id = None;
        s.last_event_at = Some(an_hour_ago);
    })
    .await;
    let yard = rig.yard(&id).await;
    let log = rig.conversation_files().join(format!("fake/{id}.jsonl"));
    common::direct::until("the conversation is written", || log.exists()).await;
    std::fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let session = rig.session(&id).await;
    std::fs::write(folder(&session).join(".switchyard/slow-end"), "sleep 1\n").unwrap();

    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    event_of(&mut rig, &id, &yard.launch(), "SessionEnd", json!({})).await;

    let session = rig
        .wait_for(&id, "switched or asked", |s| {
            s.get("switching").is_none() || s["switching"]["phase"] == "asks"
        })
        .await;
    assert_eq!(session["agent"], "codex", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_remark_of_a_switch_that_asks_survives_a_restart() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    switch(&mut rig, &id, "codex", json!({"remark": "use staging"})).await;
    asks(&mut rig, &id).await;
    yard.ended().await;
    restart(&mut rig).await;

    let extra = json!({"accept_gaps": true, "when": "now"});
    switch(&mut rig, &id, "codex", extra).await;
    let session = switched(&mut rig, &id, "codex").await;

    let yard = rig.yard(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(given.contains("use staging"), "{given}");
}

// ---- the owner's words are whole somewhere ----

#[tokio::test(flavor = "multi_thread")]
async fn long_words_are_whole_in_the_history_and_the_message_says_so() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({"remark": "keep the API"})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "what codex did", &now()).await;
    switch(&mut rig, &id, "claude", json!({})).await;
    yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;
    let long = format!("JOINED START {} JOINED END", "w ".repeat(10 * 1024));
    let (yard, _) = brought_back(&mut rig, &id, yard, Some(&long)).await;
    let launch = yard.launch();
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;

    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;

    let history = history(&session);
    assert!(history.contains(&long), "the joined words are whole");
    assert!(history.contains("keep the API"));
    let given = received(&session, &launch).await;
    assert!(given.contains("keep the API"), "{given}");
    assert!(given.contains("JOINED START"), "{given}");
    let named = format!("handover-{id}.md.");
    assert!(
        given.contains("It is cut here; the whole is in ") && given.contains(&named),
        "{given}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn words_cut_at_a_launch_are_put_into_the_history() {
    let mut rig = engines_rig().await;
    let (id, yard) = untaken_way_back(&mut rig).await;
    let long = format!("OLDEST WORDS {} NEWEST WORDS", "w ".repeat(60 * 1024));

    let (yard, given) = brought_back(&mut rig, &id, yard, Some(&long)).await;

    assert!(!given.contains("OLDEST WORDS"));
    assert!(given.contains("NEWEST WORDS"));
    let session = rig.session(&id).await;
    assert!(history(&session).contains(&long), "{:?}", yard.launch().env);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_switch_forgets_its_remark() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    switch(&mut rig, &id, "codex", json!({"remark": "never mind this"})).await;
    asks(&mut rig, &id).await;
    yard.ended().await;
    rig.ok("sessions.switch_cancel", json!({"id": id})).await;

    let extra = json!({"accept_gaps": true, "when": "now"});
    switch(&mut rig, &id, "codex", extra).await;
    let session = switched(&mut rig, &id, "codex").await;

    let yard = rig.yard(&id).await;
    let given = received(&session, &yard.launch()).await;
    assert!(!given.contains("never mind this"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_given_up_leaves_no_false_gap_behind() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let first = rig.yard(&id).await;
    first.close_terminal();
    first.ended().await;
    let an_hour_ago = chrono::Utc::now() - chrono::TimeDelta::hours(1);
    restart_with(&mut rig, &id, |s| {
        s.conversation_id = None;
        s.last_event_at = Some(an_hour_ago);
    })
    .await;
    let yard = rig.yard(&id).await;
    let log = rig.conversation_files().join(format!("fake/{id}.jsonl"));
    common::direct::until("the conversation is written", || log.exists()).await;
    std::fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let session = rig.session(&id).await;
    let state = folder(&session).join(".switchyard");
    std::fs::write(state.join("slow-end"), "sleep 1\n").unwrap();
    // The history cannot be written: the switch is given up after the old engine stopped.
    let history = state.join(format!("handover-{id}.md"));
    std::fs::create_dir(&history).unwrap();
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    event_of(&mut rig, &id, &yard.launch(), "SessionEnd", json!({})).await;
    rig.wait_for(&id, "given up", |s| s.get("switching").is_none())
        .await;
    std::fs::remove_dir(&history).unwrap();

    switch(&mut rig, &id, "codex", json!({})).await;

    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_agent_with_an_unreadable_run_record_is_not_removed() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    yard.ended().await;
    rig.stop_core().await;
    let record = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, "half a rec").unwrap();
    rig.start_core().await;

    let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;

    assert_eq!(removed["removed"], json!([]), "{removed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn options_say_which_engine_is_at_its_limit() {
    let mut rig = engines_rig().await;
    let claude = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    rig.event(&claude, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let options = rig
        .ok("sessions.switch_options", json!({"id": codex}))
        .await;
    let spent = option(&options, "claude");
    assert_eq!(spent["limit_reached"], true, "{options}");
    // Only a guess: no time is told.
    assert!(spent.get("resets_at").is_none(), "{options}");
    assert_eq!(spent["available"], true, "{options}");
    let free = option(&options, "opencode");
    assert!(free.get("limit_reached").is_none(), "{options}");
    assert!(free.get("resets_at").is_none(), "{options}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_follows_the_end_of_a_turn_is_waited_for() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "Stop", json!({})).await;
    still_waiting(&mut rig, &id, &yard).await;
    // One that was queued.
    later(&rig, 1);
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    later(&rig, 60);
    still_waiting(&mut rig, &id, &yard).await;

    turn_ends(&mut rig, &id).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_of_core_does_not_take_an_apps_terminal_for_the_owners_own() {
    let mut rig = engines_rig().await;
    rig.cfg.adopt_window = Duration::from_secs(600);
    rig.stop_core().await;
    rig.start_core().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    turn_ends(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;

    // No app has registered yet, and the run is not adopted.
    rig.stop_core().await;
    drop(app);
    rig.start_core().await;
    later(&rig, 31);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let session = rig.session(&id).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
    assert_eq!(session["agent"], "claude", "{session}");

    let mut app = app_client(&rig).await;
    later(&rig, 31);
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_lost_its_connection_is_waited_for() {
    let mut rig = engines_rig().await;
    let (id, app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    drop(app);
    turn_ends(&mut rig, &id).await;
    still_waiting(&mut rig, &id, &yard).await;

    let mut app = app_client(&rig).await;
    later(&rig, 31);
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_during_the_engine_check_keeps_the_engine() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    std::fs::write(rig.root.join("codex-slow"), "").unwrap();
    turn_ends(&mut rig, &id).await;
    let running = rig.root.join("codex-slow-running");
    common::direct::until("the check runs", || running.exists()).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;

    tokio::time::sleep(Duration::from_secs(3)).await;
    still_waiting(&mut rig, &id, &yard).await;
    std::fs::remove_file(rig.root.join("codex-slow")).unwrap();
    turn_ends(&mut rig, &id).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_choice_with_finished_still_waits_for_the_unsent_text() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    turn_ends(&mut rig, &id).await;
    switch_when_finished(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, Some("owner_input")).await;

    let session = switch(&mut rig, &id, "opencode", json!({"when": "finished"})).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
    assert_eq!(session["switching"]["to"], "opencode", "{session}");
    still_waiting(&mut rig, &id, &yard).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_not_connected_is_waited_for() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let mut host = host.unwrap();
    rig.add_host("box").await;
    let id = id_of(&rig.scratch(json!({"host": "box"})).await);
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .finish_then_switch_for_test(&id, AgentKind::Codex)
        .unwrap();

    later(&rig, 60);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let session = rig.session(&id).await;
    assert_eq!(session["switching"]["phase"], "finishing", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_core_does_not_know_ends_the_waiting_switch() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    yard.close_terminal();
    yard.ended().await;
    restart_with(&mut rig, &id, |s| s.host = "gone".into()).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .finish_then_switch_for_test(&id, AgentKind::Codex)
        .unwrap();

    rig.wait_for(&id, "not waiting", |s| s.get("switching").is_none())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_time_of_the_last_message_outlives_a_restart_of_core() {
    let mut rig = engines_rig().await;
    rig.cfg.adopt_window = Duration::from_secs(600);
    rig.stop_core().await;
    rig.start_core().await;
    let (id, app, _yard) = hosted_in_turn(&mut rig).await;
    rig.event(&id, "Stop", json!({})).await;

    rig.stop_core().await;
    drop(app);
    rig.start_core().await;
    let mut app = app_client(&rig).await;
    later(&rig, 6);
    switch_when_finished(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    assert!(check["submitted_at"].is_string(), "{check}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_is_told_once_that_unsent_text_holds_the_switch() {
    let mut rig = engines_rig().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    turn_ends(&mut rig, &id).await;
    switch_when_finished(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;

    let waits = "t waits to switch to Codex: there may be unsent text at its prompt.";
    later(&rig, 90);
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;
    let said = common::direct::notices(&mut listener, "waiting_on_you", 0).await;
    assert!(
        !said.iter().any(|body| body == waits),
        "too early: {said:?}"
    );

    later(&rig, 40);
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;
    let said = common::direct::notices(&mut listener, "waiting_on_you", 1).await;
    assert_eq!(
        said.iter().filter(|body| *body == waits).count(),
        1,
        "{said:?}"
    );

    later(&rig, 600);
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;
    let said = common::direct::notices(&mut listener, "waiting_on_you", 0).await;
    assert!(!said.iter().any(|body| body == waits), "twice: {said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_at_the_end_of_a_turn_is_waited_for_unless_switched_now() {
    let mut rig = engines_rig().await;
    let asks = json!({"last_assistant_message": "Shall I go on?"});
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "Stop", asks.clone()).await;
    assert!(rig.session(&id).await.get("question").is_some());
    later(&rig, 3600);
    still_waiting(&mut rig, &id, &yard).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    turn_ends(&mut rig, &id).await;
    switched(&mut rig, &id, "codex").await;

    let (id, _yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "Stop", asks).await;
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn words_that_the_app_could_not_type_are_tried_again() {
    let mut rig = engines_rig().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    not_typed(&mut rig, &id, &told, "failed").await;
    nothing_typed(&mut app).await;
    later(&rig, 31);
    let told = typed(&mut app, "wind_down").await;
    not_typed(&mut rig, &id, &told, "no_terminal").await;
    later(&rig, 31);
    typed(&mut app, "wind_down").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_under_way_is_not_turned_back_into_a_waiting_one() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let _claimed = engine
        .claim_for_test(&id, AgentKind::Codex, SwitchPhase::Stopping)
        .unwrap();

    let refused = engine.finish_then_switch_for_test(&id, AgentKind::Opencode);

    assert!(refused.is_err(), "{refused:?}");
    let session = rig.session(&id).await;
    assert_eq!(session["switching"]["phase"], "stopping", "{session}");
    assert_eq!(session["switching"]["to"], "codex", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stay_after_the_waiting_switch_has_begun_keeps_the_engine_as_chosen_by_hand() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .switch_back_for_test(&id, AgentKind::Claude)
        .await
        .unwrap();
    let launch = yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;
    // A switch by itself only waits while the setting wants it.
    on_limit(&mut rig, &["codex", "claude"]).await;
    engine
        .finish_then_switch_for_test(&id, AgentKind::Codex)
        .unwrap();
    yard.ignore_core();
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 6);
    rig.wait_for(&id, "stopping", |s| s["switching"]["phase"] == "stopping")
        .await;
    let after = rig.ok("sessions.switch_cancel", json!({"id": id})).await;

    assert!(after["engines"][0].get("by_itself").is_none(), "{after}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_another_subagent_does_not_end_the_waiting_for_one() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let one = json!({"agent_id": "a1"});
    rig.event(&id, "SubagentStart", one.clone()).await;
    // One that started before Core listened.
    rig.event(&id, "SubagentStop", json!({"agent_id": "a0"}))
        .await;
    turn_ends(&mut rig, &id).await;
    still_waiting(&mut rig, &id, &yard).await;

    rig.event(&id, "SubagentStop", one).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_was_interrupted_is_not_called_finished() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    rig.event(&id, "Interrupt", json!({})).await;
    later(&rig, 6);

    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(!given.contains("finished its task"), "{given}");
    assert!(
        given.contains("The owner switched this agent to you."),
        "{given}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_fails_for_now_keeps_the_waiting_switch_and_says_why_once() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let remark = json!({"when": "finished", "remark": "use staging"});
    switch(&mut rig, &id, "codex", remark).await;
    let broken = rig.root.join("codex-broken");
    std::fs::write(&broken, "").unwrap();
    turn_ends(&mut rig, &id).await;

    let why = "t waits to switch to Codex: codex did not answer --version.";
    let said = notices_until(&mut listener, why).await;
    assert_eq!(said.iter().filter(|b| *b == why).count(), 1, "{said:?}");
    later(&rig, 31);
    still_waiting(&mut rig, &id, &yard).await;
    let said = common::direct::notices(&mut listener, "waiting_on_you", 0).await;
    assert!(!said.iter().any(|b| b == why), "twice: {said:?}");

    std::fs::remove_file(&broken).unwrap();
    later(&rig, 31);
    let session = switched(&mut rig, &id, "codex").await;
    let launch = yard.start_number(2).await;
    let given = received(&session, &launch).await;
    assert!(given.contains("use staging"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_is_gone_ends_the_waiting_switch_and_keeps_the_remark() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    let remark = json!({"when": "finished", "remark": "use staging"});
    switch(&mut rig, &id, "codex", remark).await;
    std::fs::remove_file(rig.root.join("codex")).unwrap();
    turn_ends(&mut rig, &id).await;
    rig.wait_for(&id, "not waiting", |s| s.get("switching").is_none())
        .await;
    assert_eq!(rig.session(&id).await["agent"], "claude");

    engine_program(&rig.root, "codex");
    switch(&mut rig, &id, "codex", json!({})).await;
    let session = switched(&mut rig, &id, "codex").await;
    let launch = yard.start_number(2).await;
    let given = received(&session, &launch).await;
    assert!(given.contains("use staging"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_of_an_engine_that_is_no_longer_waited_for_ends_nothing() {
    let mut rig = engines_rig().await;
    let (id, yard) = own_terminal_in_turn(&mut rig).await;
    switch(&mut rig, &id, "opencode", json!({"when": "finished"})).await;
    let slow = rig.root.join("opencode-slow");
    std::fs::write(&slow, "").unwrap();
    std::fs::write(rig.root.join("opencode-old"), "").unwrap();
    turn_ends(&mut rig, &id).await;
    let running = rig.root.join("opencode-slow-running");
    common::direct::until("the check runs", || running.exists()).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let session = switch(&mut rig, &id, "codex", json!({"when": "finished"})).await;
    assert_eq!(session["switching"]["to"], "codex", "{session}");

    tokio::time::sleep(Duration::from_secs(4)).await;
    still_waiting(&mut rig, &id, &yard).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_engine_is_checked_while_text_holds_the_switch() {
    let mut rig = engines_rig().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    std::fs::write(rig.root.join("codex-slow"), "").unwrap();
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    turn_ends(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, Some("owner_input")).await;

    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!rig.root.join("codex-slow-running").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_prompt_line_is_checked_again_after_a_slow_engine_check() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch_when_finished(&mut rig, &id).await;
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    std::fs::write(rig.root.join("codex-slow"), "").unwrap();
    turn_ends(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, None).await;
    let running = rig.root.join("codex-slow-running");
    common::direct::until("the check runs", || running.exists()).await;
    later(&rig, 5);

    let again = typed(&mut app, "check_empty").await;
    answer(&mut rig, &again, Some("owner_input")).await;
    still_waiting(&mut rig, &id, &yard).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_worked_while_its_switch_waited_is_told_to_go_on() {
    let mut rig = engines_rig().await;
    let (id, mut app, yard) = hosted_in_turn(&mut rig).await;
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    talk(&mut rig, &id, &launch, "done with all", &now()).await;
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 6);
    let engine = rig.core.as_ref().unwrap().engine.clone();
    // A switch by itself only waits while the setting wants it.
    on_limit(&mut rig, &["claude", "codex"]).await;
    engine
        .finish_then_switch_for_test(&id, AgentKind::Claude)
        .unwrap();
    let check = typed(&mut app, "check_empty").await;
    text_at_the_prompt(&mut rig, &id, &check).await;

    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 31);
    // The watcher may or may not have seen the turn, and had it told to wind down.
    let mut check = next_typed(&mut app).await;
    if check["reason"] == "wind_down" {
        // Core waits for the answer before it looks again.
        answer(&mut rig, &check, None).await;
        check = typed(&mut app, "check_empty").await;
    }
    answer(&mut rig, &check, None).await;

    let session = switched(&mut rig, &id, "claude").await;
    assert_eq!(session["state"], "running", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_line_that_cannot_be_checked_is_not_called_unsent_text() {
    let mut rig = engines_rig().await;
    let (id, mut app, _yard) = hosted_in_turn(&mut rig).await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    turn_ends(&mut rig, &id).await;
    switch_when_finished(&mut rig, &id).await;
    let check = typed(&mut app, "check_empty").await;
    not_typed(&mut rig, &id, &check, "failed").await;

    later(&rig, 130);
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, Some("failed")).await;
    let waits = "t waits to switch to Codex: its prompt line cannot be checked. \
                 Switch now moves it.";
    notices_until(&mut listener, waits).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_is_free_as_soon_as_the_switch_is_said_to_be_over() {
    let mut rig = engines_rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let claim = || engine.claim_for_test(&id, AgentKind::Codex, SwitchPhase::Stopping);
    let first = claim().unwrap();

    engine.not_switching_for_test(&id);
    let second = claim();
    assert!(second.is_ok(), "{:?}", second.err());

    // The end of the first task leaves the second switch alone.
    drop(first);
    assert!(claim().is_err());
    let session = rig.session(&id).await;
    assert_eq!(session["switching"]["phase"], "stopping", "{session}");
}

// ---- going on by itself at a limit ----

/// Settings: switch at a limit, with these engines in this order.
async fn on_limit(rig: &mut Rig, order: &[&str]) {
    set_on_limit(rig, true, order).await;
}

async fn set_on_limit(rig: &mut Rig, on: bool, order: &[&str]) {
    let mut settings = rig.ok("settings.get", Value::Null).await;
    let order: Vec<Value> = order
        .iter()
        .map(|agent| json!({"agent": agent, "use": true}))
        .collect();
    settings["on_limit"] = json!({"on": on, "order": order});
    rig.ok("settings.save", json!({"settings": settings})).await;
}

/// An agent of `engine` in a terminal of the app, in a turn.
async fn hosted(rig: &mut Rig, engine: &str) -> (String, Yard) {
    let extra = json!({"agent": engine, "first_prompt": TASK});
    let id = id_of(&rig.scratch(extra).await);
    let yard = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    talk(rig, &id, &yard.launch(), "hello", "2026-01-02T10:00:00Z").await;
    event_of(rig, &id, &yard.launch(), "UserPromptSubmit", json!({})).await;
    (id, yard)
}

fn core_now(rig: &Rig) -> chrono::DateTime<chrono::Utc> {
    let ahead = rig
        .cfg
        .clock_ahead
        .load(std::sync::atomic::Ordering::SeqCst);
    chrono::Utc::now() + chrono::TimeDelta::seconds(ahead)
}

/// The status line of Claude: full, and new again in `minutes`.
async fn full_for(rig: &mut Rig, id: &str, minutes: i64) -> i64 {
    let resets = (core_now(rig) + chrono::TimeDelta::minutes(minutes)).timestamp();
    let limits = json!({"five_hour": {"used_percentage": 100.0, "resets_at": resets}});
    let params = json!({"session_id": id, "rate_limits": limits, "auto_continue": true});
    rig.ok("hook.status_line", params).await;
    resets
}

/// A limit stops the engine of this launch.
async fn limit(rig: &mut Rig, id: &str, launch: &Launch) {
    event_of(
        rig,
        id,
        launch,
        "StopFailure",
        json!({"error": "rate_limit"}),
    )
    .await;
}

/// Claude is stopped by a limit that is over in `minutes`.
async fn claude_limit(rig: &mut Rig, id: &str, launch: &Launch, minutes: i64) -> i64 {
    limit(rig, id, launch).await;
    full_for(rig, id, minutes).await
}

/// The app finds nothing typed at the prompt.
async fn prompt_is_empty(rig: &mut Rig, app: &mut common::Client) {
    let check = typed(app, "check_empty").await;
    answer(rig, &check, None).await;
}

async fn listener(rig: &Rig) -> common::Client {
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    listener
}

async fn said(listener: &mut common::Client, kind: &str, expected: usize) -> Vec<String> {
    common::direct::notices(listener, kind, expected).await
}

fn tab<'a>(session: &'a Value, agent: &str) -> &'a Value {
    let tabs = session["engines"].as_array().unwrap();
    tabs.iter().find(|tab| tab["agent"] == agent).unwrap()
}

/// Claude, moved to the next engine of `order` by a limit that is over in `minutes`.
async fn moved_on(
    rig: &mut Rig,
    app: &mut common::Client,
    order: &[&str],
    minutes: i64,
) -> (String, Yard, Launch) {
    on_limit(rig, order).await;
    let (id, yard) = hosted(rig, "claude").await;
    claude_limit(rig, &id, &yard.launch(), minutes).await;
    prompt_is_empty(rig, app).await;
    let launch = yard.start_number(2).await;
    switched(rig, &id, order[1]).await;
    event_of(rig, &id, &launch, "UserPromptSubmit", json!({})).await;
    (id, yard, launch)
}

const ALL: [&str; 3] = ["claude", "codex", "opencode"];

#[tokio::test(flavor = "multi_thread")]
async fn claude_stops_and_codex_goes_on_with_the_notice() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    let resets = claude_limit(&mut rig, &id, &yard.launch(), 60).await;

    let check = typed(&mut app, "check_empty").await;
    assert_eq!(check["steps"], json!([]));
    assert_eq!(yard.starts(), 1, "not before the app answered");
    answer(&mut rig, &check, None).await;

    let launch = yard.start_number(2).await;
    let session = switched(&mut rig, &id, "codex").await;
    let given = received(&session, &launch).await;
    assert!(
        given.contains("stopped at the limit of its plan"),
        "{given}"
    );
    assert_eq!(tab(&session, "codex")["by_itself"], true, "{session}");
    let paused = tab(&session, "claude")["limit_resets_at"].as_str().unwrap();
    let paused: chrono::DateTime<chrono::Utc> = paused.parse().unwrap();
    assert_eq!(paused.timestamp(), resets);
    assert_eq!(
        said(&mut listener, "limit_continued", 1).await,
        ["t continues with Codex: Claude Code reached its limit."]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_tab_keeps_a_told_reset_and_no_guess() {
    let mut rig = engines_rig().await;
    let (id, _yard) = working_agent(&mut rig, "claude", "hello").await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let session = switched(&mut rig, &id, "codex").await;
    // Only the guess of five hours: no time is kept.
    assert!(
        tab(&session, "claude").get("limit_resets_at").is_none(),
        "{session}"
    );

    let (id, _yard) = working_agent(&mut rig, "claude", "hello").await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let resets = full_for(&mut rig, &id, 60).await;
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    let session = switched(&mut rig, &id, "codex").await;
    let paused = tab(&session, "claude")["limit_resets_at"].as_str().unwrap();
    let paused: chrono::DateTime<chrono::Utc> = paused.parse().unwrap();
    assert_eq!(paused.timestamp(), resets);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_the_reset_it_goes_back_after_a_clean_cutoff() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    nothing_typed(&mut app).await;

    later(&rig, 62 * 60);
    let told = typed(&mut app, "wind_down").await;
    let words = told["steps"][0]["paste"].as_str().unwrap();
    assert!(
        words.ends_with("Claude Code takes over from you."),
        "{words}"
    );
    answer(&mut rig, &told, None).await;
    assert_eq!(yard.starts(), 2, "nothing is stopped in the middle");
    event_of(&mut rig, &id, &codex, "Stop", json!({})).await;
    let check = typed(&mut app, "check_empty").await;
    assert_eq!(yard.starts(), 2, "not before the app answered");
    answer(&mut rig, &check, None).await;

    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;
    let given = received(&session, &launch).await;
    assert!(given.contains("finished its task"), "{given}");
    assert_eq!(tab(&session, "claude")["by_itself"], true, "{session}");
    assert_eq!(
        said(&mut listener, "limit_continued", 2).await[1],
        "t is back with Claude Code: its limit is over."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_agent_goes_back_without_a_message() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    event_of(&mut rig, &id, &codex, "Stop", json!({})).await;

    later(&rig, 62 * 60);
    // No telling: the first thing asked is whether the prompt is empty.
    let check = typed(&mut app, "check_empty").await;
    assert_eq!(yard.starts(), 2, "not before the app answered");
    answer(&mut rig, &check, None).await;
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "claude").await;
    assert!(!launch.argv.contains(&"--".to_string()), "no first message");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn all_spent_waits_and_the_first_free_one_goes_on() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &["claude", "codex"]).await;
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    set_own(&mut rig, &other, false).await;
    rig.event(&other, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    let resets = claude_limit(&mut rig, &id, &yard.launch(), 60).await;

    let at = chrono::DateTime::from_timestamp(resets, 0).unwrap();
    let at = at.with_timezone(&chrono::Local).format("%H:%M");
    let notices = said(&mut listener, "limit_waits", 1).await;
    assert_eq!(
        notices,
        [format!(
            "t waits: no engine is left. Claude Code is new first, at {at}."
        )]
    );
    nothing_typed(&mut app).await;

    // Also with `continue_after_limit` off. Claude gets its own three minutes first.
    later(&rig, 62 * 60);
    tokio::time::sleep(Duration::from_millis(700)).await;
    later(&rig, 4 * 60);
    let told = typed(&mut app, "limit_reset").await;
    assert_eq!(
        told["steps"],
        json!([{"paste": "Continue where you stopped."}, {"key": "enter"}])
    );
    assert_eq!(rig.session(&id).await["agent"], "claude");
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_agent_moves_to_the_engine_that_is_free_first() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &["claude", "codex"]).await;
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    set_own(&mut rig, &other, false).await;
    rig.event(&other, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 304).await;
    nothing_typed(&mut app).await;

    // Codex's guess of five hours is over, Claude Code's limit is not.
    later(&rig, 302 * 60);
    let check = typed(&mut app, "check_empty").await;
    assert_eq!(yard.starts(), 1, "not before the app answered");
    answer(&mut rig, &check, None).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
}

/// This agent has its own choice: off, or on with no other engine.
async fn set_own(rig: &mut Rig, id: &str, on: bool) {
    let own = json!({"on": on, "order": []});
    rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn off_does_nothing_and_continue_after_limit_works_as_before() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    set_on_limit(&mut rig, false, &ALL).await;
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["continue_after_limit"] = json!(true);
    rig.ok("settings.save", json!({"settings": settings})).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 5).await;
    nothing_typed(&mut app).await;

    later(&rig, 6 * 60);
    tokio::time::sleep(Duration::from_millis(700)).await;
    later(&rig, 4 * 60);
    let told = typed(&mut app, "limit_reset").await;
    answer(&mut rig, &told, None).await;
    let session = rig.session(&id).await;
    assert_eq!(session["limit_stop"]["continued"], 1, "{session}");
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn unsent_text_means_no_switch_and_a_notice() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    let check = typed(&mut app, "check_empty").await;
    answer(&mut rig, &check, Some("owner_input")).await;

    later(&rig, 60);
    nothing_typed(&mut app).await;
    assert_eq!(
        said(&mut listener, "limit_waits", 1).await,
        ["t stays with Claude Code: there may be unsent text at its prompt."]
    );
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("limit_stop").is_some(), "{session}");
    assert_eq!(yard.starts(), 1);

    // An app that does not answer counts as text.
    let (id, yard) = hosted(&mut rig, "claude").await;
    later(&rig, 25);
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    typed(&mut app, "check_empty").await;
    later(&rig, 31);
    assert_eq!(said(&mut listener, "limit_waits", 1).await.len(), 1);
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_agents_move_twenty_seconds_apart() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut agents = Vec::new();
    for _ in 0..10 {
        agents.push(hosted(&mut rig, "claude").await);
    }
    for (id, yard) in &agents {
        claude_limit(&mut rig, id, &yard.launch(), 300).await;
    }
    // Turned on for all of them at once.
    on_limit(&mut rig, &ALL).await;
    for moved in 1..=10 {
        prompt_is_empty(&mut rig, &mut app).await;
        nothing_typed(&mut app).await;
        common::direct::until("one more has moved", || {
            agents.iter().filter(|(_, yard)| yard.starts() == 2).count() == moved
        })
        .await;
        later(&rig, 20);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_does_not_start_gives_the_next_one_its_turn() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    std::fs::write(rig.root.join("codex-fails"), "").unwrap();
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    prompt_is_empty(&mut rig, &mut app).await;

    let session = rig
        .wait_for(&id, "with OpenCode", |s| {
            s["agent"] == "opencode" && s.get("switching").is_none()
        })
        .await;
    assert_ne!(session["state"], "failed", "{session}");
    let tabs = session["engines"].as_array().unwrap();
    assert!(tabs.iter().all(|t| t["agent"] != "codex"), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn none_starts_and_it_is_back_with_its_limit() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &["claude", "codex"]).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    std::fs::write(rig.root.join("codex-fails"), "").unwrap();
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    prompt_is_empty(&mut rig, &mut app).await;

    let notices = said(&mut listener, "limit_waits", 1).await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("t stays with Claude Code: no other engine starts. Codex: "),
        "{notices:?}"
    );
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["conversation_id"], conversation, "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
    assert_eq!(session["limit_stop"]["agent"], "claude", "{session}");
    assert!(session.get("engines").is_none(), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trust_question_is_a_notice_and_nothing_else_is_tried() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 300).await;
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;

    later(&rig, 61);
    assert_eq!(
        said(&mut listener, "limit_waits", 1).await,
        ["t: Codex asks something in its terminal before it begins."]
    );
    later(&rig, 300);
    nothing_typed(&mut app).await;
    assert_eq!(rig.session(&id).await["agent"], "codex");
    assert_eq!(yard.starts(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn chosen_by_hand_it_stays() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &["codex", "claude"]).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    let launch = yard.launch();
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    switch(&mut rig, &id, "claude", json!({"when": "now"})).await;
    switched(&mut rig, &id, "claude").await;

    // Codex is higher and free.
    later(&rig, 3600);
    nothing_typed(&mut app).await;
    assert_eq!(rig.session(&id).await["agent"], "claude");
    assert_eq!(yard.starts(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_on_at_the_limit_it_acts() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    nothing_typed(&mut app).await;

    let own = json!({"on": true, "order": [{"agent": "codex", "use": true}]});
    rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
        .await;
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_stop_after_a_restart_is_left_to_the_owner() {
    let mut rig = engines_rig().await;
    rig.cfg.adopt_window = Duration::from_secs(600);
    rig.stop_core().await;
    rig.start_core().await;
    // A stop before the server has run is lost: an answer says that it runs.
    rig.ok("system.ping", Value::Null).await;
    let mut app = app_client(&rig).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    drop(app);
    rig.stop_core().await;
    rig.start_core().await;
    app = app_client(&rig).await;
    let mut listener = listener(&rig).await;

    on_limit(&mut rig, &ALL).await;
    nothing_typed(&mut app).await;
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("limit_stop").is_some(), "{session}");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_typed_after_the_reset_of_the_other_engine() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["continue_after_limit"] = json!(true);
    rig.ok("settings.save", json!({"settings": settings})).await;
    // Claude is below Codex: nothing to go back to.
    on_limit(&mut rig, &["codex", "claude"]).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 5).await;
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;

    later(&rig, 10 * 60);
    tokio::time::sleep(Duration::from_millis(700)).await;
    later(&rig, 10 * 60);
    nothing_typed(&mut app).await;
    assert_eq!(yard.starts(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gap_means_no_switch_by_itself() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    let conversation = rig.session(&id).await["conversation_id"].clone();
    let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
    std::fs::write(rig.conversation_files().join(file), "not json\n").unwrap();
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    prompt_is_empty(&mut rig, &mut app).await;

    let notices = said(&mut listener, "agent_failed", 1).await;
    assert!(notices[0].contains("Claude Code"), "{notices:?}");
    later(&rig, 60);
    nothing_typed(&mut app).await;
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert!(session.get("limit_stop").is_some(), "{session}");
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn from_opencode_it_goes_back() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, opencode) = moved_on(&mut rig, &mut app, &["claude", "opencode"], 60).await;
    event_of(&mut rig, &id, &opencode, "Stop", json!({})).await;

    later(&rig, 62 * 60);
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;
}

// ---- going on by itself: what may have changed meanwhile ----

/// This agent goes on with `engines`, whatever Settings say.
async fn own_order(rig: &mut Rig, id: &str, engines: &[&str]) {
    let order: Vec<Value> = engines
        .iter()
        .map(|agent| json!({"agent": agent, "use": true}))
        .collect();
    let own = json!({"on": true, "order": order});
    rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
        .await;
}

/// Codex is at its limit on this computer: the guess of five hours.
async fn codex_is_spent(rig: &mut Rig) {
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    set_own(rig, &other, false).await;
    rig.event(&other, "StopFailure", json!({"error": "rate_limit"}))
        .await;
}

async fn appears(path: PathBuf) {
    common::direct::until("the file is there", || path.exists()).await;
}

async fn no_switch(rig: &mut Rig, id: &str) -> Value {
    rig.wait_for(id, "no switch", |s| s.get("switching").is_none())
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_by_hand_during_the_check_is_not_undone() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    event_of(&mut rig, &id, &codex, "Stop", json!({})).await;
    std::fs::write(rig.root.join("claude-slow"), "").unwrap();
    let _ = std::fs::remove_file(rig.root.join("claude-slow-running"));
    later(&rig, 62 * 60);
    appears(rig.root.join("claude-slow-running")).await;

    switch(&mut rig, &id, "opencode", json!({"when": "now"})).await;
    switched(&mut rig, &id, "opencode").await;
    nothing_typed(&mut app).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "opencode", "{session}");
    assert!(session.get("switching").is_none(), "{session}");
    assert_eq!(yard.starts(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_that_failed_is_not_tried_again_after_continue() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &["claude", "codex"], 60).await;
    talk(&mut rig, &id, &codex, "with codex", &now()).await;
    let session = rig.session(&id).await;
    let conversation = session["conversation_id"].as_str().unwrap();
    let log = rig.cfg.home.join(format!(
        ".codex/sessions/2026/01/02/rollout-2026-01-02T03-04-05-{conversation}.jsonl"
    ));
    std::fs::write(log, "not json\n").unwrap();

    later(&rig, 62 * 60);
    prompt_is_empty(&mut rig, &mut app).await;
    assert_eq!(said(&mut listener, "agent_failed", 1).await.len(), 1);
    assert_eq!(yard.starts(), 2);
    rig.ok("sessions.continue", json!({"id": id})).await;
    let again = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    event_of(&mut rig, &id, &again.launch(), "Stop", json!({})).await;

    later(&rig, 60);
    nothing_typed(&mut app).await;
    assert_eq!(rig.session(&id).await["agent"], "codex");
    assert_eq!(again.starts(), 1);
}

/// Codex, moved to at a limit that is over now, was told to finish.
async fn finishing_to_go_back(rig: &mut Rig, app: &mut common::Client) -> (String, Yard, Launch) {
    let (id, yard, codex) = moved_on(rig, app, &["claude", "codex"], 60).await;
    later(rig, 62 * 60);
    let told = typed(app, "wind_down").await;
    answer(rig, &told, None).await;
    (id, yard, codex)
}

async fn stays_with_codex(
    rig: &mut Rig,
    app: &mut common::Client,
    (id, yard, codex): (String, Yard, Launch),
) {
    no_switch(rig, &id).await;
    event_of(rig, &id, &codex, "Stop", json!({})).await;
    later(rig, 60);
    nothing_typed(app).await;
    assert_eq!(rig.session(&id).await["agent"], "codex");
    assert_eq!(yard.starts(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_while_it_finishes_the_wait_is_dropped() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let agent = finishing_to_go_back(&mut rig, &mut app).await;
    let mut listener = listener(&rig).await;
    set_on_limit(&mut rig, false, &ALL).await;
    stays_with_codex(&mut rig, &mut app, agent).await;
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());
}

/// Claude Code is at its limit on this computer: the guess of five hours.
async fn claude_is_spent(rig: &mut Rig) {
    let other = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    set_own(rig, &other, false).await;
    rig.event(&other, "StopFailure", json!({"error": "rate_limit"}))
        .await;
}

const STAYS: &str = "t stays with Codex: Claude Code is at its limit again.";

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_is_full_again_is_not_gone_back_to() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let agent = finishing_to_go_back(&mut rig, &mut app).await;
    let mut listener = listener(&rig).await;
    claude_is_spent(&mut rig).await;
    stays_with_codex(&mut rig, &mut app, agent).await;
    assert_eq!(said(&mut listener, "limit_waits", 1).await, [STAYS]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_is_full_again_while_the_app_is_asked_is_said_once() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, codex) = finishing_to_go_back(&mut rig, &mut app).await;
    event_of(&mut rig, &id, &codex, "Stop", json!({})).await;
    later(&rig, 6);
    let check = typed(&mut app, "check_empty").await;
    let mut listener = listener(&rig).await;
    claude_is_spent(&mut rig).await;
    answer(&mut rig, &check, None).await;

    let session = no_switch(&mut rig, &id).await;
    assert_eq!(session["agent"], "codex", "{session}");
    assert_eq!(yard.starts(), 2);
    assert_eq!(said(&mut listener, "limit_waits", 1).await, [STAYS]);
}

/// The next `check_empty` within `wait`, with every telling answered on the way.
async fn next_check(rig: &mut Rig, app: &mut common::Client, wait: Duration) -> Option<Value> {
    loop {
        let told = tokio::time::timeout(wait, next_typed(app)).await.ok()?;
        if told["reason"] == "check_empty" {
            return Some(told);
        }
        answer(rig, &told, None).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_finishing_agents_stopped_together_move_twenty_seconds_apart() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &["codex", "claude"]).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let mut agents = Vec::new();
    for _ in 0..10 {
        let (id, yard) = hosted(&mut rig, "claude").await;
        engine
            .finish_then_switch_for_test(&id, AgentKind::Codex)
            .unwrap();
        agents.push((id, yard));
    }
    for (id, yard) in &agents {
        claude_limit(&mut rig, id, &yard.launch(), 300).await;
    }
    let mut moved = 0;
    while moved < 10 {
        let check = next_check(&mut rig, &mut app, Duration::from_secs(20))
            .await
            .expect("check_empty");
        // One asked while the others were still being set up may be over when it is read here:
        // its agent is asked again later.
        let typed = json!({"type_id": check["type_id"], "typed": true});
        let answered = rig.client.call(1, "terminals.typed", typed).await;
        if answered.get("error").is_some() {
            continue;
        }
        moved += 1;
        let more = next_check(&mut rig, &mut app, Duration::from_millis(700)).await;
        assert!(more.is_none(), "{more:?}");
        common::direct::until("one more has moved", || {
            agents.iter().filter(|(_, yard)| yard.starts() == 2).count() == moved
        })
        .await;
        later(&rig, 20);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_during_the_check_after_a_failed_start_ends_the_tries() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    std::fs::write(rig.root.join("codex-fails"), "").unwrap();
    std::fs::write(rig.root.join("opencode-slow"), "").unwrap();
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    prompt_is_empty(&mut rig, &mut app).await;
    rig.wait_for(&id, "taken back", |s| {
        s["agent"] == "claude"
            && s.get("switching").is_none()
            && s.get("engines").is_none()
            && s["waiting_reason"] == "interrupted"
    })
    .await;

    rig.ok("sessions.continue", json!({"id": id})).await;
    let again = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let session = rig.session(&id).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("engines").is_none(), "{session}");
    assert_eq!(again.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stay_while_the_old_engine_stops_keeps_it() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    let session = rig.session(&id).await;
    std::fs::write(folder(&session).join(".switchyard/slow-end"), "sleep 2\n").unwrap();
    // Codex's own limit: a switch by itself that waited for nothing.
    later(&rig, 20);
    limit(&mut rig, &id, &codex).await;
    prompt_is_empty(&mut rig, &mut app).await;
    rig.wait_for(&id, "stopping", |s| s["switching"]["phase"] == "stopping")
        .await;

    rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    let session = no_switch(&mut rig, &id).await;
    assert_eq!(session["agent"], "codex", "{session}");
    assert!(
        tab(&session, "codex").get("by_itself").is_none(),
        "{session}"
    );
    assert_eq!(yard.starts(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_its_computer_was_away_the_log_says_whether_it_went_on() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let mut agents = Vec::new();
    for _ in 0..3 {
        let (id, yard) = hosted(&mut rig, "claude").await;
        claude_limit(&mut rig, &id, &yard.launch(), 60).await;
        engine.lose_sight_for_test(&id);
        let conversation = rig.session(&id).await["conversation_id"].clone();
        let file = format!("fake/{}.jsonl", conversation.as_str().unwrap());
        agents.push((id, yard, rig.conversation_files().join(file)));
    }

    // Its log was written since the stop: it went on by itself.
    let (went_on, _, log) = &agents[0];
    std::fs::File::options()
        .write(true)
        .open(log)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(300))
        .unwrap();
    own_order(&mut rig, went_on, &["codex"]).await;
    rig.wait_for(went_on, "no limit stop", |s| s.get("limit_stop").is_none())
        .await;
    nothing_typed(&mut app).await;

    // No log: nobody can say.
    let (unknown, _, log) = &agents[1];
    std::fs::remove_file(log).unwrap();
    own_order(&mut rig, unknown, &["codex"]).await;
    let notices = said(&mut listener, "limit_waits", 1).await;
    assert!(
        notices[0].starts_with("t stays with Claude Code: "),
        "{notices:?}"
    );
    nothing_typed(&mut app).await;

    // Nothing written since: it still waits, and moves.
    let (silent, yard, _) = &agents[2];
    own_order(&mut rig, silent, &["codex"]).await;
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(2).await;
    switched(&mut rig, silent, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_of_core_during_a_turn_then_the_limit_moves_it() {
    let mut rig = engines_rig().await;
    rig.cfg.adopt_window = Duration::from_secs(600);
    rig.stop_core().await;
    rig.start_core().await;
    let app = app_client(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    drop(app);
    rig.stop_core().await;
    rig.start_core().await;
    let mut app = app_client(&rig).await;

    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    let check = typed(&mut app, "check_empty").await;
    assert!(check["submitted_at"].is_string(), "{check}");
    answer(&mut rig, &check, None).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_dialog_holds_the_move() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let asked = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});

    let (id, yard) = hosted(&mut rig, "claude").await;
    let launch = yard.launch();
    claude_limit(&mut rig, &id, &launch, 60).await;
    event_of(&mut rig, &id, &launch, "PermissionRequest", asked.clone()).await;
    own_order(&mut rig, &id, &["codex"]).await;
    nothing_typed(&mut app).await;
    assert_eq!(yard.starts(), 1);

    // One that opens while the app is asked.
    let (other, second) = hosted(&mut rig, "claude").await;
    let launch = second.launch();
    claude_limit(&mut rig, &other, &launch, 60).await;
    own_order(&mut rig, &other, &["codex"]).await;
    let check = typed(&mut app, "check_empty").await;
    event_of(&mut rig, &other, &launch, "PermissionRequest", asked).await;
    answer(&mut rig, &check, None).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let session = rig.session(&other).await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(second.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_stopped_agents_do_not_check_the_programs_ten_times() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut agents = Vec::new();
    for _ in 0..10 {
        agents.push(hosted(&mut rig, "claude").await);
    }
    for (id, yard) in &agents {
        claude_limit(&mut rig, id, &yard.launch(), 300).await;
    }
    let checks = rig.root.join("codex-checks");
    let count = || std::fs::read_to_string(&checks).map_or(0, |text| text.lines().count());
    let before = count();
    on_limit(&mut rig, &["claude", "codex"]).await;
    prompt_is_empty(&mut rig, &mut app).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(count() - before <= 3, "{} checks", count() - before);
}

#[tokio::test(flavor = "multi_thread")]
async fn in_the_owners_own_terminal_nothing_moves_at_a_limit() {
    let mut rig = engines_rig().await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    assert_eq!(
        said(&mut listener, "limit_waits", 1).await,
        ["t stays with Claude Code: the app has no terminal for it."]
    );
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn in_the_owners_own_terminal_the_way_back_waits_for_the_turn() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "codex", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine
        .switch_back_for_test(&id, AgentKind::Claude)
        .await
        .unwrap();
    let launch = yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;

    own_order(&mut rig, &id, &["codex", "claude"]).await;
    rig.wait_for(&id, "finishing", |s| s["switching"]["phase"] == "finishing")
        .await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(yard.starts(), 3, "the turn is waited for");
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    later(&rig, 6);
    yard.start_number(4).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_on_late_after_the_reset_the_working_engine_goes_on() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 5).await;
    later(&rig, 7 * 60);
    tokio::time::sleep(Duration::from_millis(700)).await;

    // Codex is higher and free, and Claude Code's limit is over.
    own_order(&mut rig, &id, &["codex", "claude"]).await;
    nothing_typed(&mut app).await;
    later(&rig, 4 * 60);
    typed(&mut app, "limit_reset").await;
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_tried_again_says_the_task_was_finished() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &ALL).await;
    codex_is_spent(&mut rig).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 304).await;
    prompt_is_empty(&mut rig, &mut app).await;
    let opencode = yard.start_number(2).await;
    switched(&mut rig, &id, "opencode").await;
    event_of(&mut rig, &id, &opencode, "UserPromptSubmit", json!({})).await;

    later(&rig, 306 * 60);
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    std::fs::write(rig.root.join("claude-fails"), "").unwrap();
    event_of(&mut rig, &id, &opencode, "Stop", json!({})).await;
    later(&rig, 6);
    prompt_is_empty(&mut rig, &mut app).await;

    let session = switched(&mut rig, &id, "codex").await;
    let again = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    let given = received(&session, &again.launch()).await;
    assert!(given.contains("finished its task"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_check_is_not_no_engine_left() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &["claude", "codex"]).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    std::fs::write(rig.root.join("codex-broken"), "").unwrap();
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());

    std::fs::remove_file(rig.root.join("codex-broken")).unwrap();
    later(&rig, 31);
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_way_back_that_says_nothing_gives_the_notice() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    event_of(&mut rig, &id, &codex, "Stop", json!({})).await;
    later(&rig, 62 * 60);
    prompt_is_empty(&mut rig, &mut app).await;
    yard.start_number(3).await;
    switched(&mut rig, &id, "claude").await;

    later(&rig, 61);
    assert_eq!(
        said(&mut listener, "limit_waits", 1).await,
        ["t: Claude Code asks something in its terminal before it begins."]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_choice_changed_while_the_app_is_asked_drops_the_wait() {
    let off = json!({"on": false, "order": []});
    let unticked = json!({"on": true, "order": [{"agent": "codex", "use": true}]});
    // Claude Code is not higher than Codex any more.
    let lower = json!({"on": true, "order": [
        {"agent": "codex", "use": true}, {"agent": "claude", "use": true}]});
    for own in [off, unticked, lower] {
        let mut rig = engines_rig().await;
        let mut app = app_client(&rig).await;
        let (id, yard, codex) = finishing_to_go_back(&mut rig, &mut app).await;
        event_of(&mut rig, &id, &codex, "Stop", json!({})).await;
        later(&rig, 6);
        let check = typed(&mut app, "check_empty").await;
        rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
            .await;
        answer(&mut rig, &check, None).await;

        let session = no_switch(&mut rig, &id).await;
        assert_eq!(session["agent"], "codex", "{own}: {session}");
        assert_eq!(yard.starts(), 2, "{own}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_unticked_while_the_app_is_asked_is_not_moved_to() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &["claude", "codex"]).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    claude_limit(&mut rig, &id, &yard.launch(), 60).await;
    let check = typed(&mut app, "check_empty").await;
    own_order(&mut rig, &id, &["claude", "opencode"]).await;
    answer(&mut rig, &check, None).await;

    // The next look takes the order as it is now.
    prompt_is_empty(&mut rig, &mut app).await;
    let session = switched(&mut rig, &id, "opencode").await;
    let tabs = session["engines"].as_array().unwrap();
    assert!(tabs.iter().all(|t| t["agent"] != "codex"), "{session}");
}

/// The first two that are asked have text at their prompt; the third moves without any wait.
async fn two_with_text_and_a_third(
    rig: &mut Rig,
    app: &mut common::Client,
    agents: &[(String, Yard)],
) {
    let mut held: Vec<Value> = Vec::new();
    loop {
        let check = next_check(rig, app, Duration::from_secs(8))
            .await
            .expect("check_empty");
        let id = check["session_id"].clone();
        if held.len() < 2 && !held.contains(&id) {
            held.push(id);
            answer(rig, &check, Some("owner_input")).await;
            continue;
        }
        answer(rig, &check, None).await;
        let (_, yard) = agents.iter().find(|(one, _)| id == one.as_str()).unwrap();
        yard.start_number(2).await;
        return;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn text_at_two_prompts_does_not_hold_a_third_that_finished() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &["codex", "claude"]).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let mut agents = Vec::new();
    for _ in 0..3 {
        let (id, yard) = hosted(&mut rig, "claude").await;
        engine
            .finish_then_switch_for_test(&id, AgentKind::Codex)
            .unwrap();
        agents.push((id, yard));
    }
    for (id, yard) in &agents {
        claude_limit(&mut rig, id, &yard.launch(), 300).await;
    }
    two_with_text_and_a_third(&mut rig, &mut app, &agents).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn text_at_two_prompts_does_not_hold_a_third_at_a_limit() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut agents = Vec::new();
    for _ in 0..3 {
        agents.push(hosted(&mut rig, "claude").await);
    }
    for (id, yard) in &agents {
        claude_limit(&mut rig, id, &yard.launch(), 300).await;
    }
    on_limit(&mut rig, &["claude", "codex"]).await;
    two_with_text_and_a_third(&mut rig, &mut app, &agents).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_way_back_to_codex_gives_no_notice_when_it_says_nothing() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &["codex", "claude"]).await;
    let (id, yard) = hosted(&mut rig, "codex").await;
    limit(&mut rig, &id, &yard.launch()).await;
    prompt_is_empty(&mut rig, &mut app).await;
    let claude = yard.start_number(2).await;
    switched(&mut rig, &id, "claude").await;
    event_of(&mut rig, &id, &claude, "UserPromptSubmit", json!({})).await;
    event_of(&mut rig, &id, &claude, "Stop", json!({})).await;

    later(&rig, 302 * 60);
    prompt_is_empty(&mut rig, &mut app).await;
    let codex = yard.start_number(3).await;
    switched(&mut rig, &id, "codex").await;
    assert!(!codex.argv.contains(&"--".to_string()), "no first message");

    later(&rig, 61);
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_tried_again_still_tells_an_engine_that_was_here_to_go_on() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    let (id, yard, codex) = moved_on(&mut rig, &mut app, &ALL, 60).await;
    talk(&mut rig, &id, &codex, "with codex", &now()).await;
    later(&rig, 20);
    limit(&mut rig, &id, &codex).await;
    prompt_is_empty(&mut rig, &mut app).await;
    let opencode = yard.start_number(3).await;
    switched(&mut rig, &id, "opencode").await;
    event_of(&mut rig, &id, &opencode, "UserPromptSubmit", json!({})).await;

    later(&rig, 302 * 60);
    let told = typed(&mut app, "wind_down").await;
    answer(&mut rig, &told, None).await;
    std::fs::write(rig.root.join("claude-fails"), "").unwrap();
    event_of(&mut rig, &id, &opencode, "Stop", json!({})).await;
    later(&rig, 6);
    prompt_is_empty(&mut rig, &mut app).await;

    let session = switched(&mut rig, &id, "codex").await;
    let again = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    let given = received(&session, &again.launch()).await;
    // With a message, not only with its instructions: there is work left.
    assert!(again.launch().argv.contains(&"--".to_string()), "{given}");
    assert!(given.contains("finished its task"), "{given}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_line_that_cannot_be_checked_at_a_limit_is_said_once() {
    let mut rig = engines_rig().await;
    let app = app_client(&rig).await;
    let mut listener = listener(&rig).await;
    on_limit(&mut rig, &ALL).await;
    let (id, yard) = hosted(&mut rig, "claude").await;
    drop(app);
    claude_limit(&mut rig, &id, &yard.launch(), 300).await;
    // The first look comes once the reset is known.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());

    later(&rig, 121);
    assert_eq!(
        said(&mut listener, "limit_waits", 1).await,
        ["t waits to switch to Codex: its prompt line cannot be checked."]
    );
    later(&rig, 121);
    assert!(said(&mut listener, "limit_waits", 0).await.is_empty());
    assert_eq!(yard.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_to_an_engine_that_was_never_here_is_quiet_for_a_finished_agent() {
    let mut rig = engines_rig().await;
    let mut app = app_client(&rig).await;
    on_limit(&mut rig, &ALL).await;
    codex_is_spent(&mut rig).await;
    let note = rig.root.join("note.txt");
    std::fs::write(&note, "see this").unwrap();
    let extra = json!({"agent": "claude", "first_prompt": TASK, "attachments": [note]});
    let id = id_of(&rig.scratch(extra).await);
    let yard = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    let claude = yard.launch();
    talk(&mut rig, &id, &claude, "hello", "2026-01-02T10:00:00Z").await;
    event_of(&mut rig, &id, &claude, "UserPromptSubmit", json!({})).await;
    claude_limit(&mut rig, &id, &claude, 304).await;
    prompt_is_empty(&mut rig, &mut app).await;
    let opencode = yard.start_number(2).await;
    switched(&mut rig, &id, "opencode").await;
    event_of(&mut rig, &id, &opencode, "UserPromptSubmit", json!({})).await;
    event_of(&mut rig, &id, &opencode, "Stop", json!({})).await;

    later(&rig, 302 * 60);
    prompt_is_empty(&mut rig, &mut app).await;
    let launch = yard.start_number(3).await;
    let session = switched(&mut rig, &id, "codex").await;
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    let given = received(&session, &launch).await;
    assert!(!launch.argv.contains(&"--".to_string()), "{given}");
    assert!(
        given.contains("You continue the work of OpenCode"),
        "{given}"
    );
    assert!(given.contains("nothing is left to do"), "{given}");
    assert!(!given.contains("The owner switched"), "{given}");
    assert!(
        given.contains("Switchyard moved this agent to you by the owner's order of engines."),
        "{given}"
    );

    // And when it is started once more before anything was said.
    let (_yard, given) = brought_back(&mut rig, &id, yard, None).await;
    assert!(given.contains("nothing is left to do"), "{given}");
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "waiting_on_me", "{session}");
}

// ---- a caller that comes during a switch ----

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_told_to_an_engine_that_is_being_switched() {
    let mut rig = engines_rig().await;
    for phase in [
        SwitchPhase::Stopping,
        SwitchPhase::Reading,
        SwitchPhase::Starting,
    ] {
        let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
        if phase == SwitchPhase::Reading {
            yard.close_terminal();
            yard.ended().await;
        }
        let engine = rig.core.as_ref().unwrap().engine.clone();
        let _claim = engine.claim_for_test(&id, AgentKind::Codex, phase).unwrap();
        let words = json!({"id": id, "text": "Look at the other branch."});
        let answer = rig.client.call(1, "sessions.tell", words).await;
        assert_eq!(answer["error"]["data"]["why"], "busy", "{phase:?} {answer}");
    }
}

// ---- events that name no run ----

/// `yard run` of 0.1.32 on a host outlives an update of both sides, and never names its run.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_never_names_itself_is_heard_after_a_switch() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "opencode", json!({})).await;
    yard.start_number(2).await;
    switched(&mut rig, &id, "opencode").await;

    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", json!({})).await;
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unnamed_event_of_an_ended_run_is_late_once_its_successor_names_itself() {
    let mut rig = engines_rig().await;
    let (id, yard) = working_agent(&mut rig, "claude", "hello").await;
    switch(&mut rig, &id, "opencode", json!({})).await;
    let launch = yard.start_number(2).await;
    switched(&mut rig, &id, "opencode").await;
    event_of(&mut rig, &id, &launch, "UserPromptSubmit", json!({})).await;

    rig.event(&id, "Stop", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");
    event_of(&mut rig, &id, &launch, "Stop", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "waiting_on_me");
}

// ---- a message that is too long for the line to a host ----

#[tokio::test(flavor = "multi_thread")]
async fn a_message_of_a_megabyte_on_a_host_does_not_stop_later_switches() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let mut host = host.unwrap();
    host.stop_runner().await;
    host.version = Some("0.1.33".into());
    host.start_runner();
    let bin = host.home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ALL {
        engine_program(&bin, name);
    }
    rig.add_host("box").await;
    let extra = json!({"host": "box", "agent": "claude", "first_prompt": TASK});
    let id = id_of(&rig.scratch(extra).await);
    switch(&mut rig, &id, "codex", json!({"when": "now"})).await;
    switched(&mut rig, &id, "codex").await;
    let mut listener = listener(&rig).await;

    // No terminal has taken the handover yet: the words wait with it.
    let long = format!("OLDEST WORDS {} NEWEST WORDS", "w ".repeat(512 * 1024));
    rig.ok("sessions.finish", json!({"id": id})).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.continue_with_for_test(&id, &long).await.unwrap();
    let mut terminal = common::Client::connect(&rig.cfg.socket_path).await;
    let claim = json!({"session_id": id});
    let answer = terminal.call(1, "runs.claim", claim.clone()).await;
    assert_eq!(answer["result"]["kind"], "ssh", "{answer}");
    let mut there = host.run_socket().await;
    let launch = there.call(1, "runs.claim", claim).await;
    let given = launch["result"]["argv"].to_string();
    assert!(given.contains("NEWEST WORDS"));
    assert!(given.contains("are cut here; the older part could not be kept."));
    let notices = said(&mut listener, "waiting_on_you", 1).await;
    assert_eq!(
        notices,
        ["Your message was too long: Codex gets its newest part, and the older part could not be kept."]
    );
    let run = &launch["result"]["run_id"];
    let over = json!({"session_id": id, "run_id": run, "cause": "terminal_closed"});
    for side in [&mut there, &mut terminal] {
        let answer = side.call(2, "runs.exited", over.clone()).await;
        assert!(answer.get("error").is_none(), "{answer}");
    }

    switch(&mut rig, &id, "claude", json!({"when": "now"})).await;
    let session = switched(&mut rig, &id, "claude").await;
    let history = history(&session);
    assert!(
        history.contains("not in this file"),
        "what is left out is said"
    );
}
