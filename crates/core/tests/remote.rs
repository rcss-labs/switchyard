//! The link to a host: it carries the reports and credential calls of that host's sessions.

mod common;
use common::direct::{id_of, rig_with, RemoteHost, Rig};
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use switchyard_core::api::Scope;
use switchyard_core::remote::HostLinks;
use switchyard_proto::{error_code, Event, HostStatus};
use switchyard_runner::link::LinkTimings;
use switchyard_runner::peer::{NoIncoming, Peer};
use switchyard_runner::server::{NotIntegrated, Runner, RunnerConfig};
use switchyard_runner::ssh::{SshOptions, UnixConnector};
use tokio::net::UnixStream;
use tokio::sync::watch;

const T: Duration = Duration::from_secs(5);

struct Remote {
    h: Harness,
    runner_dir: tempfile::TempDir,
    links: HostLinks,
    _stop: watch::Sender<bool>,
}

fn timings() -> LinkTimings {
    LinkTimings {
        backoff_initial: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        handshake_timeout: Duration::from_secs(3),
        ping_interval: Duration::from_millis(100),
        ping_timeout: Duration::from_secs(1),
    }
}

async fn setup() -> Remote {
    let h = start();
    let runner_dir = private_tempdir();
    let config = RunnerConfig::in_dir(runner_dir.path());
    let runner = Runner::bind(config, Arc::new(NotIntegrated)).unwrap();
    let (stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    let dispatcher = {
        // A second dispatcher over the same fake api and bus; scope is what matters here.
        use switchyard_core::dispatch::Dispatcher;
        Arc::new(Dispatcher::new(h.api.clone(), h.bus.clone(), "test".into()))
    };
    let links = HostLinks::new(dispatcher, timings(), SshOptions::default());
    links
        .add_with_connector(
            "box",
            "u@box",
            Arc::new(UnixConnector {
                path: runner_dir.path().join("control.sock"),
            }),
        )
        .unwrap();
    h.api
        .hosts
        .lock()
        .unwrap()
        .insert("s-box".into(), "box".into());
    h.api
        .hosts
        .lock()
        .unwrap()
        .insert("s-other".into(), "other".into());
    h.api
        .hosts
        .lock()
        .unwrap()
        .insert("s-local".into(), "local".into());
    let r = Remote {
        h,
        runner_dir,
        links,
        _stop: stop,
    };
    wait_for_status(&r, HostStatus::Connected).await;
    r
}

async fn wait_for_status(r: &Remote, want: HostStatus) {
    for _ in 0..200 {
        if r.links.hosts().first().map(|h| h.status) == Some(want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("host never reached {want:?}: {:?}", r.links.hosts());
}

async fn from_remote_agent(
    r: &Remote,
    method: &str,
    params: Value,
) -> Result<Value, switchyard_proto::RpcError> {
    let stream = UnixStream::connect(r.runner_dir.path().join("agent.sock"))
        .await
        .unwrap();
    let (rd, wr) = stream.into_split();
    Peer::start(rd, wr, Arc::new(NoIncoming), None)
        .call(method, params, T)
        .await
}

fn hook(session: &str) -> Value {
    json!({"session_id": session, "event": "Stop"})
}

#[tokio::test]
async fn a_remote_host_reports_for_its_own_sessions() {
    let r = setup().await;
    from_remote_agent(&r, "hook.event", hook("s-box"))
        .await
        .unwrap();
    let calls = r.h.api.calls.lock().unwrap();
    assert_eq!(
        calls.last().unwrap(),
        &(Scope::Host("box".into()), "hook.event".to_string())
    );
}

#[tokio::test]
async fn a_remote_host_cannot_touch_other_hosts_or_unknown_sessions() {
    let r = setup().await;
    for session in ["s-other", "s-local", "s-missing"] {
        for (method, params) in [
            ("hook.event", hook(session)),
            ("creds.aws", json!({"session_id": session, "binding": "b"})),
            (
                "creds.git",
                json!({"session_id": session, "operation": "get", "input": ""}),
            ),
        ] {
            let err = from_remote_agent(&r, method, params).await.unwrap_err();
            assert_eq!(err.code, error_code::NOT_FOUND, "{method} {session}");
        }
    }
    assert!(r.h.api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_link_has_no_other_methods() {
    // Core's side of the link, without the Runner's.
    let r = setup().await;
    use switchyard_core::dispatch::ScopedHandler;
    use switchyard_runner::peer::Handler;
    let handler = ScopedHandler {
        dispatcher: Arc::new(switchyard_core::dispatch::Dispatcher::new(
            r.h.api.clone(),
            r.h.bus.clone(),
            "t".into(),
        )),
        scope: Scope::Host("box".into()),
    };
    for method in [
        "sessions.list",
        "sessions.create",
        "events.subscribe",
        "hosts.add",
        "system.ping",
        "tool_files.list",
        "tool_files.read",
        "tool_files.save",
        "workspace.suggest",
    ] {
        let err = handler.handle(method, json!({})).await.unwrap_err();
        assert_eq!(err.code, error_code::METHOD_NOT_FOUND, "{method}");
    }
}

#[tokio::test]
async fn core_can_run_operations_on_the_host_and_sees_disconnects() {
    let r = setup().await;
    let err = r
        .links
        .exec("box", "read_file", json!({}), T)
        .await
        .unwrap_err();
    assert!(err.message.contains("not integrated"), "{}", err.message);
    assert_eq!(
        r.links
            .call("nope", "runner.ping", Value::Null, T)
            .await
            .unwrap_err()
            .code,
        error_code::NOT_FOUND
    );

    // Subscribers hear about status changes.
    let mut client = Client::connect(&r.h.socket).await;
    client.call(1, "events.subscribe", Value::Null).await;
    // The same Core connecting again takes over the Runner, which drops Core's old link.
    let mut usurper = UnixStream::connect(r.runner_dir.path().join("control.sock"))
        .await
        .unwrap();
    let hello = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "runner.hello",
               "params": {"protocol": 3, "core_id": switchyard_runner::link::process_core_id()}})
    );
    tokio::io::AsyncWriteExt::write_all(&mut usurper, hello.as_bytes())
        .await
        .unwrap();
    let mut saw_disconnect = false;
    for _ in 0..20 {
        let Some(ev) = client.recv().await else { break };
        if let Ok(Event::HostChanged(h)) = serde_json::from_value::<Event>(ev["params"].clone()) {
            if h.status == HostStatus::Disconnected {
                saw_disconnect = true;
                break;
            }
        }
    }
    assert!(
        saw_disconnect,
        "host_changed(disconnected) was not published"
    );
}

#[tokio::test]
async fn removing_a_host_stops_its_link() {
    let r = setup().await;
    assert!(r.links.remove("box"));
    assert!(!r.links.remove("box"));
    assert!(r.links.hosts().is_empty());
    let err = from_remote_agent(&r, "hook.event", hook("s-box"))
        .await
        .unwrap_err();
    assert_eq!(err.code, error_code::INTERNAL, "Core is gone");
}

#[tokio::test]
async fn hostile_ssh_targets_cannot_be_added() {
    let r = setup().await;
    assert!(r
        .links
        .add("evil", "-oProxyCommand=touch /tmp/pwned")
        .is_err());
    assert!(r.links.add("box", "u@box").is_err(), "duplicate");
}

/// The real Core with one host, `box`, and its real Runner.
async fn with_host() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    (rig, host.unwrap())
}

/// A call as an agent on the host makes it, through its Runner. The whole response.
async fn on_host(host: &RemoteHost, method: &str, params: Value) -> Value {
    let mut yard = Client::connect(&host.run_dir.join("agent.sock")).await;
    yard.call(1, method, params).await
}

fn opening(opener: &str, extra: Value) -> Value {
    let mut params = json!({"opener": opener, "workspace": {"kind": "scratch"}});
    for (key, value) in extra.as_object().unwrap() {
        params[key] = value.clone();
    }
    params
}

async fn session_ids(rig: &mut Rig) -> Vec<String> {
    let all = rig.ok("sessions.list", Value::Null).await;
    all.as_array().unwrap().iter().map(id_of).collect()
}

#[tokio::test]
async fn an_agent_on_a_host_opens_and_lists_agents_of_that_host_only() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    let here = id_of(&rig.scratch(json!({})).await);

    let asked = opening(&opener, json!({"name": "fix"}));
    let answer = on_host(&host, "agents.open", asked).await;
    let opened = &answer["result"];
    assert_eq!(opened["host"], "box", "{answer}");
    assert_eq!(opened["name"], "fix");
    let by_opener = json!({"agent": "t", "host": "box"});
    assert_eq!(opened["opened_by"], by_opener, "{answer}");
    let named = opening(&opener, json!({"host": "box"}));
    let answer = on_host(&host, "agents.open", named).await;
    assert_eq!(answer["result"]["host"], "box", "{answer}");

    let answer = on_host(&host, "agents.list", json!({"opener": opener})).await;
    let listed = answer["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"));
    assert_eq!(listed.len(), 3, "{answer}");
    assert!(listed.iter().all(|s| s["host"] == "box"), "{answer}");
    assert!(!listed.iter().any(|s| s["id"] == *here), "{answer}");
}

#[tokio::test]
async fn a_link_cannot_name_another_host_an_inbox_item_or_attachments() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    for extra in [
        json!({"host": "local"}),
        json!({"host": "other"}),
        json!({"source_item_id": "item"}),
        json!({"attachments": ["/etc/hostname"]}),
        json!({"bundles": ["/tmp/logs.zip"]}),
    ] {
        let answer = on_host(&host, "agents.open", opening(&opener, extra.clone())).await;
        assert_eq!(
            answer["error"]["code"],
            error_code::INVALID_PARAMS,
            "{extra}: {answer}"
        );
    }
    assert_eq!(session_ids(&mut rig).await, [opener]);
}

#[tokio::test]
async fn an_agent_on_a_host_cannot_open_an_opencode_agent() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    let asked = opening(&opener, json!({"agent": "opencode"}));
    let answer = on_host(&host, "agents.open", asked).await;
    let said = (
        error_code::CONFLICT,
        "An agent cannot open an OpenCode agent. Name another one with --agent, or ask the \
         owner to open it in Switchyard.",
    );
    assert_eq!(refused(&answer), said);
    assert_eq!(session_ids(&mut rig).await, std::slice::from_ref(&opener));
}

#[tokio::test]
async fn an_opener_of_another_host_is_unknown() {
    let (mut rig, host) = with_host().await;
    let here = id_of(&rig.scratch(json!({})).await);
    for method in ["agents.open", "agents.list"] {
        let other = on_host(&host, method, opening(&here, json!({}))).await;
        let missing = on_host(&host, method, opening("no-such", json!({}))).await;
        assert_eq!(other["error"]["code"], error_code::NOT_FOUND, "{other}");
        assert_eq!(other["error"], missing["error"], "{method}");
    }
    assert_eq!(session_ids(&mut rig).await, [here]);
}

fn refused(answer: &Value) -> (i64, &str) {
    let error = &answer["error"];
    let code = error["code"].as_i64().unwrap_or_else(|| panic!("{answer}"));
    (code, error["message"].as_str().unwrap())
}

/// A second computer, `other`, with a Runner of its own.
async fn second_host(rig: &mut Rig) -> RemoteHost {
    let host = RemoteHost::start(&rig.root.join("second"), "/usr/bin/false");
    let links = rig.core.as_ref().unwrap().engine.links().unwrap();
    let link = switchyard_runner::ssh::UnixConnector {
        path: host.run_dir.join("control.sock"),
    };
    links
        .add_with_connector("other", "u@other", Arc::new(link))
        .unwrap();
    rig.wait_host("other", "connected").await;
    host
}

#[tokio::test]
async fn an_agent_on_a_host_that_is_over_opens_and_lists_nothing() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    let steps = json!({"open_draft_pr": false, "comment_back": false,
        "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": opener, "steps": steps}))
        .await;
    rig.wait_for(&opener, "done", |s| s["state"] == "done")
        .await;
    for method in ["agents.open", "agents.list"] {
        let answer = on_host(&host, method, opening(&opener, json!({}))).await;
        let said = (error_code::CONFLICT, "the agent that asks is not running");
        assert_eq!(refused(&answer), said, "{method}");
    }
    assert_eq!(session_ids(&mut rig).await, std::slice::from_ref(&opener));
    // On Core's own computer nothing changes.
    rig.ok("agents.open", opening(&opener, json!({}))).await;
    rig.ok("agents.list", json!({"opener": opener})).await;
}

#[tokio::test]
async fn a_host_has_at_most_20_agents() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    let mut others = Vec::new();
    for _ in 0..18 {
        let new = json!({"workspace": {"kind": "scratch"}, "host": "box"});
        others.push(id_of(&rig.ok("sessions.create", new).await));
    }
    let answer = on_host(&host, "agents.open", opening(&opener, json!({}))).await;
    assert_eq!(answer["result"]["host"], "box", "the 20th: {answer}");
    let answer = on_host(&host, "agents.open", opening(&opener, json!({}))).await;
    let said = (error_code::CONFLICT, "this host already has 20 agents");
    assert_eq!(refused(&answer), said, "the 21st");

    let there = second_host(&mut rig).await;
    let away = id_of(&rig.scratch(json!({"host": "other"})).await);
    let answer = on_host(&there, "agents.open", opening(&away, json!({}))).await;
    assert_eq!(answer["result"]["host"], "other", "{answer}");
    // Core's own computer is not held to it, even for that host.
    rig.ok("agents.open", opening(&opener, json!({}))).await;

    // One that is over no longer counts.
    let steps = json!({"open_draft_pr": false, "comment_back": false,
        "export_to_obsidian": false, "remove_worktree": false});
    for id in others.iter().take(2) {
        rig.wait_for(id, "prepared", |s| s["state"] != "preparing")
            .await;
        rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
            .await;
        rig.wait_for(id, "done", |s| s["state"] == "done").await;
    }
    let answer = on_host(&host, "agents.open", opening(&opener, json!({}))).await;
    assert_eq!(answer["result"]["host"], "box", "{answer}");
}

#[tokio::test]
async fn a_host_opens_at_most_10_agents_in_10_minutes() {
    let (mut rig, host) = with_host().await;
    let opener = id_of(&rig.scratch(json!({"host": "box"})).await);
    let said = (
        error_code::CONFLICT,
        "10 agents were opened from this host in the last 10 minutes; try again later",
    );
    // All at once: none of them may pass the count together with another.
    let calls: Vec<_> = (0..16)
        .map(|_| {
            let socket = host.run_dir.join("agent.sock");
            let asked = opening(&opener, json!({}));
            tokio::spawn(async move {
                let mut yard = Client::connect(&socket).await;
                yard.call(1, "agents.open", asked).await
            })
        })
        .collect();
    let mut taken = 0;
    for call in calls {
        let answer = call.await.unwrap();
        match answer.get("error") {
            None => taken += 1,
            Some(_) => assert_eq!(refused(&answer), said),
        }
    }
    assert_eq!(taken, 10);
    assert_eq!(session_ids(&mut rig).await.len(), 11);

    let there = second_host(&mut rig).await;
    let away = id_of(&rig.scratch(json!({"host": "other"})).await);
    let answer = on_host(&there, "agents.open", opening(&away, json!({}))).await;
    assert_eq!(answer["result"]["host"], "other", "{answer}");
    rig.ok("agents.open", opening(&opener, json!({}))).await;

    // A refused call does not count: after these the ten of the start still age out.
    let clock = rig.cfg.clock_ahead.clone();
    clock.fetch_add(300, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..10 {
        let answer = on_host(&host, "agents.open", opening(&opener, json!({}))).await;
        assert_eq!(refused(&answer), said, "the 11th");
    }
    clock.fetch_add(301, std::sync::atomic::Ordering::SeqCst);
    let answer = on_host(&host, "agents.open", opening(&opener, json!({}))).await;
    assert_eq!(answer["result"]["host"], "box", "{answer}");
}
