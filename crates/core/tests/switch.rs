//! Switching the engine of an agent: the owner's order of engines, who may change it, what an
//! agent can be switched to and what is refused before anything is stopped. Real Core behind its
//! socket, with a fake program for each engine.

mod common;
use common::direct::{id_of, old_runner, rig, rig_with, RemoteHost, Rig};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_core::peer;
use switchyard_proto::{error_code, RpcError, SessionState};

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

const NOT_BUILT: &str = "not built yet";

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
--version) echo "{version}"; exit 0 ;;
auth)
  [ "{name}" = opencode ] && {{ echo '[]'; exit 0; }}
  if [ -f "{out}" ]; then echo '{{"loggedIn": false}}'; else echo '{{"loggedIn": true}}'; fi
  exit 0 ;;
login) [ -f "{out}" ] && exit 1; exit 0 ;;
esac
exec "{cli}" "$@"
"#,
        out = out.display(),
        cli = cli.display(),
    );
    let path: PathBuf = root.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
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
    assert!(
        answer.get("error").is_some(),
        "the switch is not built: {answer}"
    );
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

    let error = switch_error(&mut rig, &id, json!({"when": "now"})).await;
    assert_eq!(error["message"], NOT_BUILT, "it passed the checks");

    let before = rig.session(&id).await;
    let after = rig.ok("sessions.switch_cancel", json!({"id": id})).await;
    assert_eq!(after, before, "there is no switch to cancel");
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
    for when in ["finished", "now"] {
        let error = switch_error(&mut rig, &id, json!({"when": when})).await;
        assert_eq!(error["message"], NOT_BUILT, "{when}");
    }

    let asked = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    rig.event(&id, "PermissionRequest", asked).await;
    assert_eq!(rig.session(&id).await["state"], "waiting_on_me");
    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["data"]["why"], "working", "{error}");

    rig.event(&id, "Stop", json!({})).await;
    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["message"], NOT_BUILT, "its turn is over: {error}");

    // A turn that ends with a question is over too.
    let last = json!({"last_assistant_message": "Shall I go on?"});
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", last).await;
    assert!(rig.session(&id).await.get("question").is_some());
    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["message"], NOT_BUILT, "{error}");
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
        assert_ne!(error["message"], NOT_BUILT, "{state:?}");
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

    let error = switch_error(&mut rig, &id, json!({})).await;
    assert_eq!(error["code"], error_code::CONFLICT, "{error}");
    assert_eq!(error["data"]["why"], "gaps", "{error}");
    let gaps = error["data"]["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 1, "{error}");
    assert!(gaps[0].as_str().unwrap().contains("Claude Code"), "{error}");

    let error = switch_error(&mut rig, &id, json!({"accept_gaps": true})).await;
    assert_eq!(error["message"], NOT_BUILT, "{error}");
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
