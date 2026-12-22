//! State of a directly run agent comes from hook events alone (docs/direct-terminal.md,
//! section 3): no screen. Sessions are written straight into the store; Core runs for
//! real behind its socket.

mod common;
use common::{private_tempdir, Client, PATIENCE};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::UpdateConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::Session;
use switchyard_secrets::{Broker, CommandOutput, CommandRunner, CommandSpec, Platform, Secret};
use switchyard_store::Store;

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(1),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: Arc<Store>,
    core: CoreHandle,
    socket: PathBuf,
    next: u64,
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let run = root.join("run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let cfg = CoreConfig {
        adopt_window: Duration::from_secs(5),
        offer_fresh: Duration::from_secs(30),
        sweep: switchyard_core::config::sweep_session,
        home: root.join("home"),
        data_dir: root.join("data"),
        socket_path: run.join("core.sock"),
        yard_binary: PathBuf::from("/usr/bin/true"),
        ssh_binary: PathBuf::from("/usr/bin/ssh"),
        claude_executable: None,
        programs: Arc::new(switchyard_runner::programs::ProgramFinder::new(
            root.join("home"),
            None,
            "/usr/bin:/bin".into(),
        )),
        codex_executable: None,
        user: "tester".into(),
        agent_socket_dir: root.join("agents"),
        secret_timeout: Duration::from_millis(800),
        once_retry_ttl: Duration::from_secs(2),
        monitor_interval: Duration::from_millis(150),
        usage_interval: Duration::from_secs(3600),
        machine_interval: None,
        docker: switchyard_core::config::DockerConfig::off(),
        updates: UpdateConfig {
            first_check: Duration::from_secs(3600),
            releases_url: "http://127.0.0.1:9".into(),
            ..UpdateConfig::for_this_system()
        },
    };
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let broker = Arc::new(Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs));
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    let socket = cfg.socket_path.clone();
    let core = app::start(cfg, store.clone(), broker, http).await.unwrap();
    Rig {
        _dir: dir,
        root,
        store,
        core,
        socket,
        next: 0,
    }
}

impl Rig {
    /// A session that runs directly (a terminal hosts it) and is working.
    fn add(&mut self, agent: &str, terminal: &str) -> String {
        self.next += 1;
        let id = format!("s{}", self.next);
        let path = self.root.join(&id);
        std::fs::create_dir_all(&path).unwrap();
        let mut json = json!({
            "id": id, "name": format!("n{}", self.next), "agent": agent, "host": "local",
            "workspace_kind": "scratch", "path": path, "tmux_target": "", "policy": "balanced",
            "state": "running", "created_at": "2026-03-04T10:00:00Z", "agent_started": true,
            "plan_approved": true
        });
        if terminal != "none" {
            json["terminal"] = json!(terminal);
        }
        let session: Session = serde_json::from_value(json).unwrap();
        self.store.upsert_session(&session).unwrap();
        id
    }

    async fn client(&self) -> Client {
        Client::connect(&self.socket).await
    }

    /// The agent's own socket: the only one that serves hooks that wait.
    async fn agent(&self, id: &str) -> Client {
        // No `yard run` stands behind these sessions, so the mark has to say whose hook this is.
        Client::connect_as(id, &self.core.engine.open_agent_socket(id).unwrap()).await
    }

    async fn permission(&self, id: &str, params: Value) -> Value {
        let r = self
            .agent(id)
            .await
            .call(1, "hook.permission", params)
            .await;
        assert!(r.get("error").is_none(), "{r}");
        r["result"].clone()
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        let r = self.client().await.call(1, method, params).await;
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    async fn event(&self, id: &str, event: &str, payload: Value) {
        self.ok(
            "hook.event",
            json!({"session_id": id, "event": event, "payload": payload}),
        )
        .await;
    }

    fn session(&self, id: &str) -> Session {
        self.store.get_session(id).unwrap().unwrap()
    }

    async fn wait_for(&self, id: &str, what: &str, test: impl Fn(&Session) -> bool) -> Session {
        let until = Instant::now() + PATIENCE;
        loop {
            let s = self.session(id);
            if test(&s) {
                return s;
            }
            assert!(Instant::now() < until, "never: {what}; now {s:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn ask(&self, id: &str, command: &str) -> String {
        let v = self
            .ok(
                "hook.check",
                json!({"session_id": id, "tool_name": "Bash", "tool_input": {"command": command}}),
            )
            .await;
        assert_eq!(v["mode"], "ask", "{v}");
        v["approval_id"].as_str().unwrap().to_string()
    }
}

fn state(s: &Session) -> (String, Option<String>) {
    let v = serde_json::to_value(s).unwrap();
    (
        v["state"].as_str().unwrap().to_string(),
        v["waiting_reason"].as_str().map(str::to_string),
    )
}

fn idle(s: &Session) -> bool {
    state(s) == ("waiting_on_me".into(), Some("question".into()))
}

fn working(s: &Session) -> bool {
    state(s) == ("running".into(), None)
}

#[tokio::test]
async fn stop_makes_idle_and_keeps_the_last_message() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    rig.event(&id, "Stop", json!({"last_assistant_message": "All done."}))
        .await;
    let s = rig.wait_for(&id, "idle", idle).await;
    assert_eq!(s.last_message.as_deref(), Some("All done."));
    assert!(s.last_event_at.is_some());
    // the owner sends the next prompt: working again
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "more"}))
        .await;
    rig.wait_for(&id, "working", working).await;
    rig.core.stop().await;
}

#[tokio::test]
async fn interrupt_makes_idle_for_both_agents() {
    let mut rig = rig().await;
    for agent in ["claude", "codex"] {
        let id = rig.add(agent, "live");
        rig.event(
            &id,
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": {}}),
        )
        .await;
        rig.event(&id, "Interrupt", json!({})).await;
        rig.wait_for(&id, "idle", idle).await;
    }
    rig.core.stop().await;
}

#[tokio::test]
async fn stop_failure_shows_error() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(
        &id,
        "StopFailure",
        json!({"error": "rate_limit", "error_details": "429 Too Many Requests"}),
    )
    .await;
    let s = rig.wait_for(&id, "idle", idle).await;
    let text = s.last_message.unwrap();
    assert!(
        text.contains("rate_limit") && text.contains("429"),
        "{text}"
    );
    rig.core.stop().await;
}

#[tokio::test]
async fn ask_user_question_is_question() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let v = rig
        .ok(
            "hook.check",
            json!({"session_id": id, "tool_name": "AskUserQuestion", "tool_input": {"questions": []}}),
        )
        .await;
    assert_ne!(v["mode"], "block", "{v}");
    rig.wait_for(&id, "question", idle).await;
    // answered: the tool ran
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "AskUserQuestion", "tool_input": {}}),
    )
    .await;
    rig.wait_for(&id, "working", working).await;
    rig.core.stop().await;
}

#[tokio::test]
async fn permission_request_without_policy_approval_is_terminal_reason() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let v = rig
        .permission(
            &id,
            json!({"session_id": id, "tool_name": "Bash", "tool_input": {"command": "ls"}}),
        )
        .await;
    assert_eq!(v["answer"], "undecided");
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    // the owner answered there: the tool ran
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
    )
    .await;
    rig.wait_for(&id, "working", working).await;
    // a dialog Core cannot see, found by Claude's Notification
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "permission_prompt"}),
    )
    .await;
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    rig.core.stop().await;
}

#[tokio::test]
async fn no_session_start_in_time_is_terminal_reason_and_first_event_clears_it() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.core.engine.note_run_started(&id);
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    rig.event(
        &id,
        "SessionStart",
        json!({"source": "startup", "session_id": "conv-1"}),
    )
    .await;
    let s = rig.wait_for(&id, "working", working).await;
    assert_eq!(s.conversation_id.as_deref(), Some("conv-1"));
    // and once it has started, silence is not a dialog
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(working(&rig.session(&id)));
    rig.core.stop().await;
}

async fn decide(rig: &Rig, approval: &str, decision: &str, note: Option<&str>) -> Value {
    let mut params = json!({"id": approval, "decision": decision, "answered_from": "app"});
    if let Some(n) = note {
        params["note"] = json!(n);
    }
    rig.client().await.call(7, "approvals.decide", params).await
}

#[tokio::test]
async fn permission_hook_returns_app_decision() {
    for (decision, note, want) in [
        ("once", None, "allow"),
        ("session", None, "allow"),
        ("deny", Some("not that one"), "deny"),
    ] {
        let mut rig = rig().await;
        let id = rig.add("claude", "live");
        let approval = rig.ask(&id, "frobnicate | sh").await;
        let mut waiting = rig.agent(&id).await;
        waiting
            .send(
                3,
                "hook.permission",
                json!({"session_id": id, "tool_name": "Bash",
                    "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 30}),
            )
            .await;
        // nothing is answered while the owner has not decided
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(
            rig.session(&id).waiting_reason,
            Some(switchyard_proto::WaitingReason::Approval)
        );
        // with no prompt on screen: the app's answer is only recorded
        let r = decide(&rig, &approval, decision, note).await;
        assert!(r.get("error").is_none(), "{r}");
        let answer = loop {
            let v = waiting.recv().await.unwrap();
            if v["id"] == 3 {
                break v["result"].clone();
            }
        };
        assert_eq!(answer["answer"], want, "{decision}");
        if let Some(n) = note {
            assert!(answer["message"].as_str().unwrap().contains(n));
        }
        rig.core.stop().await;
    }
}

#[tokio::test]
async fn permission_hook_gives_up_before_timeout_without_deciding() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let approval = rig.ask(&id, "frobnicate | sh").await;
    let started = Instant::now();
    let v = rig
        .permission(
            &id,
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 1}),
        )
        .await;
    assert_eq!(v["answer"], "undecided");
    assert!(started.elapsed() < Duration::from_secs(5));
    // the dialog is the terminal's now; the approval stays open for the app too
    let pending = rig.store.get_approval(&approval).unwrap().unwrap();
    assert!(pending.decision.is_none());
    rig.core.stop().await;
}

#[tokio::test]
async fn a_pending_approval_of_another_call_is_not_this_dialogs() {
    // never answer one call's dialog with the decision for another
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.ask(&id, "frobnicate | sh").await;
    let v = rig
        .permission(
            &id,
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": "rm -rf /"}, "wait_seconds": 30}),
        )
        .await;
    assert_eq!(v["answer"], "undecided");
    rig.core.stop().await;
}

#[tokio::test]
async fn terminal_answer_settles_as_today_and_the_app_cannot_answer_again() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let approval = rig.ask(&id, "frobnicate | sh").await;
    let mut waiting = rig.agent(&id).await;
    waiting
        .send(
            3,
            "hook.permission",
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 30}),
        )
        .await;
    // the owner presses Yes in Claude's own dialog: the tool runs
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "Bash", "tool_input": {"command": "frobnicate | sh"}}),
    )
    .await;
    let done = rig.store.get_approval(&approval).unwrap().unwrap();
    assert_eq!(
        done.decision,
        Some(switchyard_proto::ApprovalDecision::Once)
    );
    assert_eq!(
        done.answered_from,
        Some(switchyard_proto::AnsweredFrom::Terminal)
    );
    // the app's late answer is refused: it is counted once
    let r = decide(&rig, &approval, "deny", None).await;
    assert!(r["error"]["code"].is_i64(), "{r}");
    let after = rig.store.get_approval(&approval).unwrap().unwrap();
    assert_eq!(
        after.decision,
        Some(switchyard_proto::ApprovalDecision::Once)
    );
    // The call it was about has run: a hook that is still alive must not allow another one.
    let v = waiting.recv().await.unwrap();
    assert_eq!(v["result"]["answer"], "undecided");
    // answered first in the app, then the tool's PostToolUse: stays the app's
    let second = rig.ask(&id, "other | sh").await;
    decide(&rig, &second, "once", None).await;
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "Bash", "tool_input": {"command": "other | sh"}}),
    )
    .await;
    let kept = rig.store.get_approval(&second).unwrap().unwrap();
    assert_eq!(
        kept.answered_from,
        Some(switchyard_proto::AnsweredFrom::App)
    );
    rig.core.stop().await;
}

#[tokio::test]
async fn a_hook_that_went_away_does_not_use_up_the_answer() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let approval = rig.ask(&id, "frobnicate | sh").await;
    let question = json!({"session_id": id, "tool_name": "Bash",
        "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 30});
    let mut waiting = rig.agent(&id).await;
    waiting.send(3, "hook.permission", question.clone()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(waiting);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = decide(&rig, &approval, "once", None).await;
    assert!(r.get("error").is_none(), "{r}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The agent asks for the same call again: the answer is still there, once.
    let again = rig.permission(&id, question).await;
    assert_eq!(again["answer"], "allow", "{again}");
    rig.core.stop().await;
}

#[tokio::test]
async fn a_hook_that_waits_is_denied_when_the_session_ends_under_it() {
    let mut rig = rig().await;
    let id = rig.add("codex", "live");
    let approval = rig.ask(&id, "frobnicate | sh").await;
    let mut waiting = rig.agent(&id).await;
    waiting
        .send(
            3,
            "hook.permission",
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": "frobnicate | sh"}, "approval_id": approval, "wait_seconds": 30}),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut s = rig.session(&id);
    s.state = switchyard_proto::SessionState::Failed;
    rig.store.upsert_session(&s).unwrap();
    let v = waiting.recv().await.unwrap();
    assert_eq!(v["result"]["answer"], "deny", "{v}");
    rig.core.stop().await;
}

/// Hooks outlive their run for a moment, and nobody knows a caller without a mark.
#[tokio::test]
async fn without_a_run_the_mark_says_whose_hook_it_is() {
    let mut rig = rig().await;
    let (own, other) = (rig.add("claude", "none"), rig.add("claude", "none"));
    let socket = rig.core.engine.open_agent_socket(&own).unwrap();
    let call = json!({"session_id": own, "tool_name": "Read", "tool_input": {"file_path": "x"}});
    let mut hook = Client::connect_as(&own, &socket).await;
    let r = hook.call(1, "hook.check", call.clone()).await;
    assert_eq!(r["result"]["mode"], "allow", "{r}");
    for mut wrong in [
        Client::connect_as(&other, &socket).await,
        Client::connect(&socket).await,
    ] {
        let r = wrong.call(1, "hook.check", call.clone()).await;
        assert_eq!(r["error"]["code"], -32003, "{r}");
    }
}

/// The owner can answer a few milliseconds after the question was asked, before Claude's own
/// question reaches the hook. That answer is still the answer, whatever it is.
#[tokio::test]
async fn an_answer_that_comes_before_the_hook_still_reaches_it() {
    for (decision, want) in [("session", "allow"), ("deny", "deny")] {
        let mut rig = rig().await;
        let id = rig.add("claude", "live");
        let approval = rig.ask(&id, "frobnicate | sh").await;
        let r = decide(&rig, &approval, decision, None).await;
        assert!(r.get("error").is_none(), "{r}");
        let v = rig
            .permission(
                &id,
                json!({"session_id": id, "tool_name": "Bash",
                    "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 5}),
            )
            .await;
        assert_eq!(v["answer"], want, "{decision}: {v}");
        // used up: the same dialog is not answered twice from one decision
        let again = rig
            .permission(
                &id,
                json!({"session_id": id, "tool_name": "Bash",
                    "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": 1}),
            )
            .await;
        assert_eq!(again["answer"], "undecided", "{decision}: {again}");
        rig.core.stop().await;
    }
}

/// Many calls wait at once: each hook gets the answer to its own call and nothing else.
#[tokio::test]
async fn thirty_six_waiting_hooks_each_get_their_own_answer() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    let mut hooks = Vec::new();
    for n in 0..36 {
        let command = format!("frobnicate {n} | sh");
        let approval = rig.ask(&id, &command).await;
        let mut hook = rig.agent(&id).await;
        hook.send(
            n + 10,
            "hook.permission",
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": command}, "wait_seconds": 30}),
        )
        .await;
        hooks.push((n, approval, hook));
    }
    for (n, approval, _) in &hooks {
        let decision = if n % 2 == 0 { "session" } else { "deny" };
        let r = decide(&rig, approval, decision, Some("no")).await;
        assert!(r.get("error").is_none(), "{n}: {r}");
    }
    for (n, _, hook) in &mut hooks {
        let answer = loop {
            let v = hook
                .recv()
                .await
                .unwrap_or_else(|| panic!("hook {n} lost its connection"));
            if v["id"] == *n + 10 {
                break v["result"]["answer"].clone();
            }
        };
        assert_eq!(
            answer,
            if *n % 2 == 0 { "allow" } else { "deny" },
            "hook {n}"
        );
    }
    rig.core.stop().await;
}

/// An answer goes to the hook that waits for it, and only to that one.
#[tokio::test]
async fn an_answer_a_hook_waited_for_is_not_given_a_second_time() {
    for (decision, want) in [("session", "allow"), ("deny", "deny")] {
        let mut rig = rig().await;
        let id = rig.add("claude", "live");
        let approval = rig.ask(&id, "frobnicate | sh").await;
        let call = |wait: u64| {
            json!({"session_id": id, "tool_name": "Bash",
                "tool_input": {"command": "frobnicate | sh"}, "wait_seconds": wait})
        };
        let (first, _) = tokio::join!(rig.permission(&id, call(8)), async {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            decide(&rig, &approval, decision, None).await
        });
        assert_eq!(first["answer"], want, "{decision}: {first}");
        let again = rig.permission(&id, call(1)).await;
        assert_eq!(again["answer"], "undecided", "{decision}: {again}");
        rig.core.stop().await;
    }
}
