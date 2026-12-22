//! Remote host scoping: a Runner link may only make hook and credential calls for its own
//! host's sessions.

mod common;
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
    let mut config = RunnerConfig::in_dir(runner_dir.path());
    config.check_marker = false; // the calls come from this test, not from an agent
    let runner = Runner::bind(config, Arc::new(NotIntegrated)).unwrap();
    let (stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    let dispatcher = {
        // A second dispatcher over the same fake api and bus; scope is what matters here.
        use switchyard_core::admin::AdminTokens;
        use switchyard_core::dispatch::Dispatcher;
        Arc::new(Dispatcher::new(
            h.api.clone(),
            h.bus.clone(),
            AdminTokens::system(Duration::from_secs(300)),
            "test".into(),
        ))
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
    json!({"session_id": session, "tool_name": "Bash", "tool_input": {"command": "ls"}})
}

#[tokio::test]
async fn a_remote_host_can_check_hooks_for_its_own_sessions() {
    let r = setup().await;
    let v = from_remote_agent(&r, "hook.check", hook("s-box"))
        .await
        .unwrap();
    assert_eq!(v["mode"], "allow");
    let calls = r.h.api.calls.lock().unwrap();
    assert_eq!(
        calls.last().unwrap(),
        &(Scope::Host("box".into()), "hook.check".to_string())
    );
}

#[tokio::test]
async fn a_remote_host_cannot_touch_other_hosts_or_unknown_sessions() {
    let r = setup().await;
    for session in ["s-other", "s-local", "s-missing"] {
        for (method, params) in [
            ("hook.check", hook(session)),
            (
                "hook.event",
                json!({"session_id": session, "event": "Stop"}),
            ),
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
async fn core_refuses_other_methods_even_if_the_runner_did_not() {
    // Bypass the Runner's own allowlist by calling Core's scoped dispatcher directly.
    let r = setup().await;
    use switchyard_core::dispatch::ScopedHandler;
    use switchyard_runner::peer::Handler;
    let handler = ScopedHandler {
        dispatcher: Arc::new(switchyard_core::dispatch::Dispatcher::new(
            r.h.api.clone(),
            r.h.bus.clone(),
            switchyard_core::admin::AdminTokens::system(Duration::from_secs(300)),
            "t".into(),
        )),
        scope: Scope::Host("box".into()),
    };
    for method in [
        "sessions.list",
        "admin.unlock",
        "events.subscribe",
        "hosts.add",
        "approvals.decide",
        "system.ping",
        "tool_files.list",
        "tool_files.read",
        "tool_files.save",
        "workspace.suggest",
    ] {
        let err = handler.handle(method, json!({})).await.unwrap_err();
        assert_eq!(err.code, error_code::POLICY_DENIED, "{method}");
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
               "params": {"protocol": 2, "core_id": switchyard_runner::link::process_core_id()}})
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
    let err = from_remote_agent(&r, "hook.check", hook("s-box"))
        .await
        .unwrap_err();
    assert_eq!(
        err.code,
        error_code::INTERNAL,
        "fails closed once Core is gone"
    );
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
