//! Connecting Jira, GitHub, Slack and 1Password: what is checked, what is saved and what is told.
//! The services, the Keychain and `op` are stand-ins.

mod common;
use async_trait::async_trait;
use common::direct::config;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::api::{Api, Scope};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::call::{Call, SaveSettingsParams};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;
use tokio::sync::Semaphore;

const GOOD: &str = "good-token-4c1d";
const NEWER: &str = "good-token-9e2b";
const BAD: &str = "bad-token-77aa";

/// Jira, GitHub and Slack: they accept every token that starts with `good` and is not revoked.
#[derive(Default)]
struct World {
    down: bool,
    revoked: HashSet<String>,
    github_scopes: Option<String>,
    slack_scopes: Option<String>,
    wrong_query: bool,
    /// The service answers 403: reached, and nothing learnt about the login.
    forbidden: bool,
    /// Jira's complaint about a query repeats the token.
    echo_token: bool,
    /// Requests that hold this text in their URL wait here for a permit.
    hold: Option<(String, Arc<Semaphore>)>,
    /// Yumdrake: the two tokens belong to one person.
    same_person: bool,
    /// Yumdrake: it gives two different tokens the same id.
    one_token_id: bool,
    /// Yumdrake: a limited token that may not look at logs.
    no_logs: bool,
    /// Yumdrake: the account behind the token is disabled, and the answer repeats the token.
    disabled: bool,
    /// Yumdrake: something in front of it answers instead, with a sign-in page.
    gateway: Option<u16>,
}

#[derive(Default)]
struct Services {
    world: Mutex<World>,
    held: AtomicUsize,
    requests: AtomicUsize,
    /// The URL and the token of every request.
    sent: Mutex<Vec<(String, String)>>,
}

fn token_of(request: &HttpRequest) -> String {
    use base64::Engine;
    let header = request.header_value("authorization").unwrap_or("");
    if let Some(basic) = header.strip_prefix("Basic ") {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(basic)
            .unwrap();
        let text = String::from_utf8(raw).unwrap();
        return text.split_once(':').unwrap().1.to_string();
    }
    header.strip_prefix("Bearer ").unwrap_or("").to_string()
}

#[async_trait]
impl HttpClient for Services {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let url = request.url.clone();
        let token = token_of(&request);
        self.sent.lock().unwrap().push((url.clone(), token.clone()));
        // The answer is what the world said when the request was made.
        let (answer, hold) = {
            let world = self.world.lock().unwrap();
            let hold = world.hold.clone().filter(|(part, _)| url.contains(part));
            let good = token.starts_with("good") && !world.revoked.contains(&token);
            let echoed = world.echo_token && url.ends_with("/search/jql");
            let answered = match echoed {
                true => Ok(HttpResponse::json(
                    400,
                    &json!({"errorMessages": [format!("no field {token}")]}),
                )),
                false if url.contains("/api/v1/") => yumdrake(&world, &url, &token, good),
                false => answer(&world, &url, good),
            };
            (answered, hold)
        };
        if let Some((_, gate)) = hold {
            self.held.fetch_add(1, Ordering::SeqCst);
            let _permit = gate.acquire().await;
        }
        answer
    }
}

fn answer(world: &World, url: &str, good: bool) -> Result<HttpResponse, IntakeError> {
    if world.down {
        return Err(IntakeError::Transport("connection refused".into()));
    }
    if world.forbidden {
        return Ok(HttpResponse::json(403, &json!({})));
    }
    let ok = |body: Value| Ok(HttpResponse::json(200, &body));
    let no = || {
        Ok(HttpResponse::json(
            401,
            &json!({"message": "Bad credentials"}),
        ))
    };
    let scoped = |body: Value, scopes: &Option<String>| {
        let answer = HttpResponse::json(200, &body);
        Ok(match scopes {
            Some(s) => answer.with_header("x-oauth-scopes", s),
            None => answer,
        })
    };
    if url.contains("slack.com") {
        return match good {
            false => ok(json!({"ok": false, "error": "invalid_auth"})),
            true if url.contains("auth.test") => scoped(
                json!({"ok": true, "user": "ann", "team": "Acme", "user_id": "U1"}),
                &world.slack_scopes,
            ),
            true => ok(json!({"ok": true, "messages": {"matches": []}, "todos": [], "items": []})),
        };
    }
    if url.ends_with("/search/jql") {
        // A wrong login finds nothing, and is told nothing.
        return match world.wrong_query {
            true => Ok(HttpResponse::json(
                400,
                &json!({"errorMessages": ["No field x."]}),
            )),
            false => ok(json!({"issues": [], "isLast": true})),
        };
    }
    if !good {
        return no();
    }
    if url.ends_with("/myself") {
        ok(json!({"accountId": "1", "displayName": "Ann Example"}))
    } else if url.ends_with("/approximate-count") {
        match world.wrong_query {
            true => Ok(HttpResponse::json(
                400,
                &json!({"errorMessages": ["No field x."]}),
            )),
            false => ok(json!({"count": 23})),
        }
    } else if url.ends_with("api.github.com/user") {
        scoped(json!({"login": "ann"}), &world.github_scopes)
    } else if url.contains("/search/issues") {
        ok(json!({"items": []}))
    } else {
        ok(json!([]))
    }
}

/// `GOOD` is Ann's own token; any other is the agents', of a service user.
fn yumdrake(
    world: &World,
    url: &str,
    token: &str,
    good: bool,
) -> Result<HttpResponse, IntakeError> {
    if world.down {
        return Err(IntakeError::Transport("connection refused".into()));
    }
    if let Some(status) = world.gateway {
        return Ok(HttpResponse {
            status,
            headers: Vec::new(),
            body: b"<html>Sign in</html>".to_vec(),
        });
    }
    if !good {
        let body = json!({"error": {"message": "invalid token"}});
        return Ok(HttpResponse::json(401, &body));
    }
    if world.disabled {
        let said = format!("your account is disabled ({token})");
        let body = json!({"error": {"message": said}});
        return Ok(HttpResponse::json(403, &body));
    }
    let own = token == GOOD;
    let body = if url.ends_with("/api/v1/me") {
        let grants = match world.no_logs {
            true => json!([{"action": "view"}]),
            false => json!([{"action": "view"}, {"action": "view_logs"}]),
        };
        json!({
            "id": if own || world.same_person { 7 } else { 9 },
            "name": if own { "Ann Example" } else { "Agents bot" },
            "token": {
                "id": if own || world.one_token_id { 1 } else { 2 },
                "read_only": own,
                "access": "limited",
                "grants": grants,
            },
        })
    } else {
        let run = |id: i64, by: i64| {
            json!({"id": id, "job_name": "Deploy backends", "environment": "staging",
                "state": "failed", "requested_by": by, "created_at": "2026-12-25T10:00:00Z"})
        };
        json!({"runs": [run(4812, 7), run(4813, 9)]})
    };
    Ok(HttpResponse::json(200, &body))
}

#[derive(Default)]
struct Keychain {
    items: Mutex<HashMap<String, Secret>>,
    /// The next save fails after the old value is gone, as a replaced Keychain item can.
    fail_next_set: AtomicBool,
    /// The next save waits this long for the owner, then succeeds.
    slow_next_set: Mutex<Option<Duration>>,
    /// Saves fail and leave what is stored.
    refuse_sets: AtomicBool,
}

impl KeychainBackend for Keychain {
    fn get(&self, _: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        Ok(self.items.lock().unwrap().get(account).cloned())
    }
    fn exists(&self, s: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(s, account).map(|v| v.is_some())
    }
    fn set(&self, _: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        if self.refuse_sets.load(Ordering::SeqCst) {
            return Err(KeychainError("the keychain is locked".into()));
        }
        let slow = self.slow_next_set.lock().unwrap().take();
        if let Some(wait) = slow {
            std::thread::sleep(wait);
        }
        let mut items = self.items.lock().unwrap();
        if self.fail_next_set.swap(false, Ordering::SeqCst) {
            items.remove(account);
            return Err(KeychainError("the keychain is locked".into()));
        }
        items.insert(account.into(), value.clone());
        Ok(())
    }
    fn delete(&self, _: &str, account: &str) -> Result<(), KeychainError> {
        self.items.lock().unwrap().remove(account);
        Ok(())
    }
}

#[derive(Default)]
struct Op {
    missing: AtomicBool,
}

impl CommandRunner for Op {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        assert_eq!(spec.program, "op", "no other command is expected");
        if self.missing.load(Ordering::SeqCst) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        let good = spec.env_set[0].1.expose().starts_with("good");
        Ok(CommandOutput {
            code: Some(if good { 0 } else { 1 }),
            stdout: Secret::new(
                if good {
                    r#"[{"id":"a"},{"id":"b"}]"#
                } else {
                    ""
                }
                .into(),
            ),
            stderr: if good {
                String::new()
            } else {
                "401: Unauthorized".into()
            },
        })
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    watcher: Client,
    services: Arc<Services>,
    keychain: Arc<Keychain>,
    op: Arc<Op>,
    next: u64,
    /// Every line Core sent, to look for tokens in.
    heard: Vec<String>,
}

async fn start_core(
    cfg: &CoreConfig,
    services: Arc<Services>,
    keychain: Arc<Keychain>,
    op: Arc<Op>,
) -> CoreHandle {
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(
        Broker::new(op)
            .with_platform(Platform::MacOs)
            .with_keychain(keychain),
    );
    app::start(cfg.clone(), store, broker, services)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let mut cfg = config(&root);
    cfg.connector_check_timeout = Duration::from_secs(2);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let services = Arc::new(Services::default());
    let keychain = Arc::new(Keychain::default());
    let op = Arc::new(Op::default());
    let core = start_core(&cfg, services.clone(), keychain.clone(), op.clone()).await;
    let client = Client::connect(&cfg.socket_path).await;
    let mut watcher = Client::connect(&cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    Rig {
        _dir: dir,
        cfg,
        core: Some(core),
        client,
        watcher,
        services,
        keychain,
        op,
        next: 10,
        heard: Vec::new(),
    }
}

impl Rig {
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let answer = self.client.call(self.next, method, params).await;
        self.heard.push(answer.to_string());
        answer
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params).await;
        assert!(answer.get("error").is_none(), "{method} failed: {answer}");
        answer["result"].clone()
    }

    async fn err(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params).await;
        assert!(
            answer.get("error").is_some(),
            "{method} should fail: {answer}"
        );
        answer["error"].clone()
    }

    async fn entry(&mut self, name: &str) -> Value {
        let list = self.ok("connectors.list", Value::Null).await;
        let entries = list.as_array().unwrap();
        entries.iter().find(|c| c["name"] == name).unwrap().clone()
    }

    async fn connect_jira(&mut self, token: &str) -> Value {
        let params = json!({"name": "jira", "site": "team.atlassian.net",
            "email": "ann@example.com", "token": token});
        self.ok("connectors.connect", params).await
    }

    async fn connect(&mut self, name: &str, token: &str) -> Value {
        self.ok("connectors.connect", json!({"name": name, "token": token}))
            .await
    }

    async fn refresh(&mut self) -> Vec<String> {
        let answer = self.ok("inbox.refresh", Value::Null).await;
        serde_json::from_value(answer["errors"].clone()).unwrap()
    }

    async fn settings(&mut self) -> Value {
        self.ok("settings.get", Value::Null).await
    }

    fn token(&self, account: &str) -> Option<String> {
        let items = self.keychain.items.lock().unwrap();
        items.get(account).map(|s| s.expose().to_string())
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.services.world.lock().unwrap()
    }

    fn hold(&self, part: &str) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        self.world().hold = Some((part.into(), gate.clone()));
        gate
    }

    async fn wait_held(&self) {
        for _ in 0..400 {
            if self.services.held.load(Ordering::SeqCst) > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no request was made");
    }

    /// The events sent until nothing more comes for a moment.
    async fn events(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        while let Ok(Some(line)) =
            tokio::time::timeout(Duration::from_millis(300), self.watcher.recv_forever()).await
        {
            self.heard.push(line.to_string());
            events.push(line["params"].clone());
        }
        events
    }

    async fn notices(&mut self) -> Vec<Value> {
        let events = self.events().await;
        let notices = events.into_iter().filter(|e| e["type"] == "notice");
        notices.map(|e| e["data"].clone()).collect()
    }

    async fn restart(&mut self) {
        self.core.take().unwrap().stop().await;
        let core = start_core(
            &self.cfg,
            self.services.clone(),
            self.keychain.clone(),
            self.op.clone(),
        )
        .await;
        self.core = Some(core);
        self.client = Client::connect(&self.cfg.socket_path).await;
        self.watcher = Client::connect(&self.cfg.socket_path).await;
        self.watcher.call(1, "events.subscribe", Value::Null).await;
    }

    /// Statements of the test on Core's database, to make a write fail.
    fn database(&self, sql: &str) {
        let store = Store::open(self.cfg.db_path()).unwrap();
        // A statement that answers no row is an error of this function, after it ran.
        let _ = store.raw_text(sql);
    }
}

#[tokio::test]
async fn connect_checks_the_login_then_saves_token_site_and_email_together() {
    let mut rig = rig().await;
    assert_eq!(rig.entry("jira").await["state"], "not_set");
    let pasted = format!("\u{feff} {GOOD}\r\n");
    let params = json!({"name": "jira", "site": "https://Team.atlassian.net/jira/your-work",
        "email": " ann@example.com ", "token": pasted});
    let entry = rig.ok("connectors.connect", params).await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry["is_set"], true);
    assert_eq!(entry["account"], "Ann Example");
    assert_eq!(entry["place"], "team.atlassian.net");
    assert!(entry["checked_at"].is_string() && entry["worked_at"].is_string());
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
    let settings = rig.settings().await;
    assert_eq!(settings["jira_base_url"], "https://team.atlassian.net");
    assert_eq!(settings["jira_email"], "ann@example.com");
    assert_eq!(settings["enabled_sources"], json!(["jira"]));
    assert_eq!(rig.entry("jira").await, entry);
    let events = rig.events().await;
    assert!(
        events.iter().any(|e| e["type"] == "connectors_changed"),
        "{events:?}"
    );
}

#[tokio::test]
async fn a_refused_login_changes_nothing() {
    let mut rig = rig().await;
    let before = rig.connect_jira(GOOD).await;
    let settings = rig.settings().await;
    let params = json!({"name": "jira", "site": "other.atlassian.net", "email": "bo@x.io",
        "token": BAD});
    let error = rig.err("connectors.connect", params).await;
    assert_eq!(error["code"], -32011, "{error}");
    assert_eq!(error["data"]["field"], "token");
    assert_eq!(error["data"]["reason"], error["message"]);
    let said = error["message"].as_str().unwrap();
    assert!(said.contains("email") && said.contains("token"), "{said}");
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await, settings);
    assert_eq!(rig.entry("jira").await, before);
}

#[tokio::test]
async fn what_is_not_entered_is_named_by_its_field() {
    let mut rig = rig().await;
    for (params, field) in [
        (json!({"name": "github"}), "token"),
        (
            json!({"name": "jira", "token": GOOD, "email": "a@b.c"}),
            "site",
        ),
        (
            json!({"name": "jira", "token": GOOD, "email": "a@b.c", "site": "a b"}),
            "site",
        ),
        (
            json!({"name": "jira", "token": GOOD, "site": "team"}),
            "email",
        ),
    ] {
        let error = rig.err("connectors.connect", params.clone()).await;
        assert_eq!(error["code"], -32011, "{params}: {error}");
        assert_eq!(error["data"]["field"], field, "{params}");
    }
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), 0);
    let error = rig
        .err("connectors.connect", json!({"name": "dropbox"}))
        .await;
    assert_eq!(error["code"], -32602);
}

#[tokio::test]
async fn an_unreachable_service_saves_nothing_unless_told_not_to_check() {
    let mut rig = rig().await;
    rig.world().down = true;
    let params = json!({"name": "github", "token": GOOD});
    let error = rig.err("connectors.connect", params).await;
    assert_eq!(error["code"], -32012, "{error}");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .starts_with("GitHub cannot be reached"));
    assert_eq!(rig.token("github"), None);
    assert_eq!(rig.settings().await["enabled_sources"], json!([]));

    let asked = rig.services.requests.load(Ordering::SeqCst);
    let params = json!({"name": "github", "token": GOOD, "unchecked": true});
    let entry = rig.ok("connectors.connect", params).await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), asked);
    assert_eq!(rig.token("github").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await["enabled_sources"], json!(["github"]));
}

#[tokio::test]
async fn a_check_that_hangs_ends_and_saves_nothing() {
    let mut rig = rig().await;
    let _gate = rig.hold("api.github.com");
    let started = std::time::Instant::now();
    let error = rig
        .err(
            "connectors.connect",
            json!({"name": "github", "token": GOOD}),
        )
        .await;
    assert_eq!(error["code"], -32012, "{error}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(rig.token("github"), None);
}

/// The app's Cancel closes the connection it called on.
#[tokio::test]
async fn a_connection_that_closes_during_the_check_saves_nothing() {
    let mut rig = rig().await;
    let gate = rig.hold("api.github.com");
    let mut form = Client::connect(&rig.cfg.socket_path).await;
    form.send(
        1,
        "connectors.connect",
        json!({"name": "github", "token": GOOD}),
    )
    .await;
    rig.wait_held().await;
    drop(form);
    tokio::time::sleep(Duration::from_millis(300)).await;
    gate.add_permits(10);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rig.token("github"), None);
    assert_eq!(rig.settings().await["enabled_sources"], json!([]));
    assert_eq!(rig.entry("github").await["state"], "not_set");
}

#[tokio::test]
async fn without_a_token_the_saved_one_is_used() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let params = json!({"name": "jira", "site": "other", "token": ""});
    let entry = rig.ok("connectors.connect", params).await;
    assert_eq!(entry["place"], "other.atlassian.net", "{entry}");
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await["jira_email"], "ann@example.com");
}

#[tokio::test]
async fn a_token_that_cannot_be_stored_leaves_everything_as_it_was() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let settings = rig.settings().await;
    rig.keychain.fail_next_set.store(true, Ordering::SeqCst);
    let params = json!({"name": "jira", "site": "other", "email": "bo@x.io", "token": NEWER});
    let error = rig.err("connectors.connect", params).await;
    assert_eq!(error["code"], -32004, "{error}");
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await, settings);

    rig.keychain.fail_next_set.store(true, Ordering::SeqCst);
    let error = rig
        .err(
            "connectors.set_token",
            json!({"name": "jira", "token": NEWER}),
        )
        .await;
    assert_eq!(error["code"], -32004, "{error}");
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
}

#[tokio::test]
async fn settings_that_cannot_be_stored_bring_the_previous_token_back() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let settings = rig.settings().await;
    rig.database("CREATE TRIGGER t BEFORE UPDATE ON settings BEGIN SELECT RAISE(ABORT, 'no'); END");
    let params = json!({"name": "jira", "site": "other", "email": "bo@x.io", "token": NEWER});
    rig.err("connectors.connect", params).await;
    assert_eq!(rig.token("jira").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await, settings);
    // With no token before, none is left behind.
    rig.err(
        "connectors.connect",
        json!({"name": "github", "token": GOOD}),
    )
    .await;
    assert_eq!(rig.token("github"), None);
}

#[tokio::test]
async fn missing_permissions_are_no_refusal() {
    let mut rig = rig().await;
    rig.world().github_scopes = Some("gist".into());
    let entry = rig.connect("github", GOOD).await;
    assert_eq!(entry["state"], "incomplete", "{entry}");
    assert_eq!(entry["missing"], json!(["repo"]));
    assert_eq!(rig.token("github").as_deref(), Some(GOOD));
    // A fine-grained token lists no scopes, which is not a missing one.
    rig.world().github_scopes = None;
    let entry = rig.connect("github", GOOD).await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry.get("missing"), None);

    rig.world().slack_scopes = Some("reactions:read,users:read,search:read".into());
    let entry = rig.connect("slack", GOOD).await;
    assert_eq!(entry["state"], "incomplete", "{entry}");
    assert_eq!(
        entry["missing"],
        json!([
            "channels:history",
            "groups:history",
            "im:history",
            "mpim:history"
        ])
    );
    rig.world().slack_scopes = Some(
        "reactions:read,channels:history,groups:history,im:history,mpim:history,users:read".into(),
    );
    let entry = rig.connect("slack", GOOD).await;
    assert_eq!(entry["state"], "connected", "{entry}");
}

#[tokio::test]
async fn a_poll_finds_a_login_that_is_no_longer_accepted_and_says_so_once() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    rig.events().await;
    rig.world().revoked.insert(GOOD.into());
    let errors = rig.refresh().await;
    assert_eq!(errors, ["GitHub no longer accepts this token."]);
    let entry = rig.entry("github").await;
    assert_eq!(entry["state"], "refused", "{entry}");
    assert_eq!(entry["problem"], "GitHub no longer accepts this token.");
    assert_eq!(entry["account"], "ann");
    let notices = rig.notices().await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["kind"], "connector_refused");
    assert_eq!(notices[0]["connector"], "github");
    rig.refresh().await;
    assert!(rig.notices().await.is_empty());
    rig.restart().await;
    assert_eq!(rig.entry("github").await["state"], "refused");
    rig.refresh().await;
    assert!(rig.notices().await.is_empty());
}

#[tokio::test]
async fn jira_with_a_wrong_login_is_not_an_empty_inbox() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    rig.world().revoked.insert(GOOD.into());
    assert_eq!(
        rig.refresh().await,
        ["Jira no longer accepts this email and token."]
    );
    assert_eq!(rig.entry("jira").await["state"], "refused");
}

#[tokio::test]
async fn only_the_third_failure_in_a_row_makes_a_connection_unreachable() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    for round in 1..=3 {
        rig.world().down = true;
        let errors = rig.refresh().await;
        assert!(
            errors[0].starts_with("GitHub cannot be reached"),
            "{errors:?}"
        );
        let state = rig.entry("github").await["state"].clone();
        assert_eq!(
            state,
            if round < 3 {
                "connected"
            } else {
                "unreachable"
            },
            "{round}"
        );
    }
    let entry = rig.entry("github").await;
    assert!(entry["worked_at"].is_string(), "{entry}");
    rig.world().down = false;
    rig.refresh().await;
    assert_eq!(rig.entry("github").await["state"], "connected");
    // A success starts the count again.
    rig.world().down = true;
    rig.refresh().await;
    rig.refresh().await;
    assert_eq!(rig.entry("github").await["state"], "connected");
}

#[tokio::test]
async fn a_poll_with_the_old_token_does_not_mark_the_new_one_as_refused() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    rig.events().await;
    rig.world().revoked.insert(GOOD.into());
    let gate = rig.hold("/search/issues");
    let mut poller = Client::connect(&rig.cfg.socket_path).await;
    poller.send(1, "inbox.refresh", Value::Null).await;
    rig.wait_held().await;
    rig.connect("github", NEWER).await;
    gate.add_permits(100);
    poller.recv().await.unwrap();
    assert_eq!(rig.entry("github").await["state"], "connected");
    assert!(rig.notices().await.is_empty());
}

#[tokio::test]
async fn a_query_jira_does_not_understand_is_told_apart_from_a_bad_login() {
    let mut rig = rig().await;
    let params = json!({"jql": "x = 1"});
    let error = rig.err("connectors.test_query", params.clone()).await;
    assert_eq!(error["data"]["field"], "token", "{error}");
    rig.connect_jira(GOOD).await;
    assert_eq!(
        rig.ok("connectors.test_query", params.clone()).await,
        json!({"count": 23})
    );

    rig.world().wrong_query = true;
    let error = rig.err("connectors.test_query", params).await;
    assert_eq!(error["code"], -32011, "{error}");
    assert_eq!(
        error["data"],
        json!({"field": "jql", "reason": "No field x."})
    );
    let errors = rig.refresh().await;
    assert!(errors[0].starts_with("Jira: No field x."), "{errors:?}");
    let entry = rig.entry("jira").await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert!(entry["problem"].as_str().unwrap().contains("No field x."));
    let change = json!({"settings": {"jira_jql": "project = DO"}});
    rig.ok("settings.save", change).await;
    assert_eq!(rig.entry("jira").await.get("problem"), None);
}

#[tokio::test]
async fn a_token_saved_without_a_check_is_named_after_the_first_poll() {
    let mut rig = rig().await;
    rig.ok(
        "connectors.set_token",
        json!({"name": "github", "token": GOOD}),
    )
    .await;
    let entry = rig.entry("github").await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    rig.ok(
        "settings.save",
        json!({"settings": {"enabled_sources": ["github"]}}),
    )
    .await;
    assert_eq!(rig.refresh().await, Vec::<String>::new());
    let entry = rig.entry("github").await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry["account"], "ann");
}

#[tokio::test]
async fn a_new_token_from_the_command_line_forgets_what_was_known() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    rig.ok(
        "connectors.set_token",
        json!({"name": "github", "token": NEWER}),
    )
    .await;
    let entry = rig.entry("github").await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    assert_eq!(entry.get("account"), None);
}

#[tokio::test]
async fn check_asks_the_service_with_the_saved_token() {
    let mut rig = rig().await;
    let none = rig.ok("connectors.check", json!({"name": "slack"})).await;
    assert_eq!(none["state"], "not_set");
    rig.connect("slack", GOOD).await;
    rig.world().down = true;
    let entry = rig.ok("connectors.check", json!({"name": "slack"})).await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
    assert_eq!(
        entry["problem"],
        "Slack cannot be reached: no answer. Check your network."
    );
    rig.world().down = false;
    rig.world().revoked.insert(GOOD.into());
    let entry = rig.ok("connectors.check", json!({"name": "slack"})).await;
    assert_eq!(entry["state"], "refused", "{entry}");
    assert_eq!(entry["problem"], "Slack no longer accepts this token.");
}

#[tokio::test]
async fn disconnect_deletes_the_token_and_keeps_what_was_typed() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let before = rig.settings().await;
    let store = Store::open(rig.cfg.db_path()).unwrap();
    let item = serde_json::from_value(json!({"id": "jira:DO-1", "source": "jira",
        "external_id": "DO-1", "url": "u", "title": "t", "body": "", "status": "open",
        "seen": false, "dismissed": false, "updated_at": "2026-01-01T00:00:00Z"}))
    .unwrap();
    store.upsert_source_item(&item).unwrap();
    let entry = rig
        .ok("connectors.disconnect", json!({"name": "jira"}))
        .await;
    assert_eq!(entry["state"], "not_set", "{entry}");
    assert_eq!(entry["is_set"], false);
    assert_eq!(entry.get("account"), None);
    assert_eq!(rig.token("jira"), None);
    let after = rig.settings().await;
    assert_eq!(after["enabled_sources"], json!([]));
    for key in ["jira_base_url", "jira_email", "jira_jql"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    let items = rig.ok("inbox.list", Value::Null).await;
    assert_eq!(items.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn what_is_known_is_there_right_after_a_restart() {
    let mut rig = rig().await;
    let before = rig.connect_jira(GOOD).await;
    rig.world().down = true;
    rig.restart().await;
    assert_eq!(rig.entry("jira").await, before);
}

#[tokio::test]
async fn one_password_is_asked_through_op() {
    let mut rig = rig().await;
    let error = rig
        .err(
            "connectors.connect",
            json!({"name": "onepassword", "token": BAD}),
        )
        .await;
    assert_eq!(error["data"]["field"], "token", "{error}");
    let entry = rig.connect("onepassword", GOOD).await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry["account"], "service account");
    assert_eq!(entry["place"], "2 vaults");
    assert_eq!(rig.token("op-service-account").as_deref(), Some(GOOD));
    assert_eq!(rig.settings().await["enabled_sources"], json!([]));
    rig.op.missing.store(true, Ordering::SeqCst);
    let error = rig
        .err(
            "connectors.connect",
            json!({"name": "onepassword", "token": NEWER}),
        )
        .await;
    assert_eq!(error["code"], -32012, "{error}");
    assert!(error["message"].as_str().unwrap().contains("not installed"));
    assert_eq!(rig.token("op-service-account").as_deref(), Some(GOOD));
}

/// An app that opened its settings before the connect, and one that does not know these settings.
#[tokio::test]
async fn settings_save_keeps_what_it_is_not_sent_and_forgets_the_login_of_another_site() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let change = json!({"settings": {"poll_interval_seconds": 300}});
    rig.ok("settings.save", change).await;
    let settings = rig.settings().await;
    assert_eq!(settings["jira_base_url"], "https://team.atlassian.net");
    assert_eq!(settings["enabled_sources"], json!(["jira"]));
    assert_eq!(rig.entry("jira").await["state"], "connected");
    let change = json!({"settings": {"jira_base_url": "https://old.atlassian.net"}});
    rig.ok("settings.save", change).await;
    let entry = rig.entry("jira").await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    assert_eq!(entry.get("account"), None);
}

#[tokio::test]
async fn no_token_is_in_an_answer_an_event_or_a_file_of_core() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    rig.connect("github", NEWER).await;
    rig.err("connectors.connect", json!({"name": "slack", "token": BAD}))
        .await;
    rig.err(
        "connectors.connect",
        json!({"name": "onepassword", "token": BAD}),
    )
    .await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    rig.world().revoked.extend([GOOD.into(), NEWER.into()]);
    rig.refresh().await;
    for name in ["github", "yumdrake", "yumdrake_agents"] {
        rig.ok("connectors.check", json!({"name": name})).await;
    }
    rig.ok("connectors.list", Value::Null).await;
    rig.events().await;
    let mut all = rig.heard.join("\n");
    for file in std::fs::read_dir(&rig.cfg.data_dir).unwrap().flatten() {
        if file.path().is_file() {
            all.push_str(&String::from_utf8_lossy(
                &std::fs::read(file.path()).unwrap(),
            ));
        }
    }
    assert!(all.contains("Ann Example"), "the entries were looked at");
    for token in [GOOD, NEWER, BAD] {
        assert!(!all.contains(token), "{token}");
    }
    let call = switchyard_core::call::Call::parse(
        "connectors.connect",
        &json!({"name": "github", "token": GOOD}),
    )
    .unwrap();
    assert!(!format!("{call:?}").contains(GOOD));
}

/// Two apps: one edits the site with the saved token while the other changes the login.
#[tokio::test]
async fn a_check_of_the_saved_token_does_not_undo_what_another_app_did_meanwhile() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    for disconnect in [false, true] {
        let gate = rig.hold("other.atlassian.net");
        let mut form = Client::connect(&rig.cfg.socket_path).await;
        form.send(
            1,
            "connectors.connect",
            json!({"name": "jira", "site": "other"}),
        )
        .await;
        rig.wait_held().await;
        rig.services.held.store(0, Ordering::SeqCst);
        match disconnect {
            false => rig.connect_jira(NEWER).await,
            true => {
                rig.ok("connectors.disconnect", json!({"name": "jira"}))
                    .await
            }
        };
        gate.add_permits(10);
        let answer = form.recv().await.unwrap();
        let entry = rig.entry("jira").await;
        if disconnect {
            assert_eq!(answer["error"]["data"]["field"], "token", "{answer}");
            assert_eq!(entry["state"], "not_set", "{entry}");
            assert_eq!(rig.settings().await["enabled_sources"], json!([]));
        } else {
            // It was the other token that was checked with this site.
            assert_eq!(answer["result"]["state"], "unchecked", "{answer}");
            assert_eq!(rig.token("jira").as_deref(), Some(NEWER));
        }
    }
}

#[tokio::test]
async fn a_jira_check_without_a_site_or_email_is_no_refusal() {
    let mut rig = rig().await;
    rig.ok(
        "connectors.set_token",
        json!({"name": "jira", "token": GOOD}),
    )
    .await;
    for (settings, missing) in [
        (json!({}), "Enter the Jira site."),
        (
            json!({"jira_base_url": "https://team.atlassian.net"}),
            "Enter your email.",
        ),
    ] {
        rig.ok("settings.save", json!({"settings": settings})).await;
        let entry = rig.ok("connectors.check", json!({"name": "jira"})).await;
        assert_eq!(entry["state"], "unchecked", "{entry}");
        assert_eq!(entry["problem"], missing);
    }
    // The poll of the inbox does not ask Jira either.
    rig.ok(
        "settings.save",
        json!({"settings": {"enabled_sources": ["jira"]}}),
    )
    .await;
    assert_eq!(rig.refresh().await, ["Jira: Enter your email."]);
    assert_eq!(rig.entry("jira").await["state"], "unchecked");
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), 0);
    assert!(rig.notices().await.is_empty());
}

#[tokio::test]
async fn connect_writes_only_the_site_and_email_it_was_given() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let gate = rig.hold("/myself");
    let mut form = Client::connect(&rig.cfg.socket_path).await;
    let params = json!({"name": "jira", "token": NEWER});
    form.send(1, "connectors.connect", params).await;
    rig.wait_held().await;
    let change = json!({"settings": {"jira_base_url": "https://moved.atlassian.net",
        "jira_email": "bo@x.io"}});
    rig.ok("settings.save", change).await;
    gate.add_permits(10);
    let answer = form.recv().await.unwrap();
    assert_eq!(answer["result"]["state"], "unchecked", "{answer}");
    let settings = rig.settings().await;
    assert_eq!(settings["jira_base_url"], "https://moved.atlassian.net");
    assert_eq!(settings["jira_email"], "bo@x.io");
}

/// macOS waiting for the owner can outlast Core's own wait.
#[tokio::test]
async fn a_token_stored_after_core_gave_up_is_taken_back() {
    let mut rig = rig().await;
    let before = rig.connect_jira(GOOD).await;
    let late = Duration::from_millis(1500);
    for method in ["connectors.connect", "connectors.set_token"] {
        *rig.keychain.slow_next_set.lock().unwrap() = Some(late);
        let error = rig
            .err(method, json!({"name": "jira", "token": NEWER}))
            .await;
        assert_eq!(error["code"], -32004, "{error}");
        tokio::time::sleep(late).await;
        assert_eq!(rig.token("jira").as_deref(), Some(GOOD), "{method}");
        assert_eq!(rig.entry("jira").await, before);
    }
    // With no token before, none stays.
    *rig.keychain.slow_next_set.lock().unwrap() = Some(late);
    rig.err(
        "connectors.connect",
        json!({"name": "github", "token": GOOD}),
    )
    .await;
    tokio::time::sleep(late).await;
    assert_eq!(rig.token("github"), None);
}

#[tokio::test]
async fn a_late_token_that_cannot_be_taken_back_is_not_shown_as_the_old_account() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    let late = Duration::from_millis(1500);
    *rig.keychain.slow_next_set.lock().unwrap() = Some(late);
    rig.err(
        "connectors.connect",
        json!({"name": "jira", "token": NEWER}),
    )
    .await;
    rig.keychain.refuse_sets.store(true, Ordering::SeqCst);
    rig.events().await;
    tokio::time::sleep(late).await;
    assert_eq!(rig.token("jira").as_deref(), Some(NEWER));
    let entry = rig.entry("jira").await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    assert_eq!(entry.get("account"), None);
}

#[tokio::test]
async fn an_answer_that_is_no_failure_to_reach_ends_the_count() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    for (down, forbidden) in [
        (true, false),
        (true, false),
        (false, true),
        (true, false),
        (true, false),
    ] {
        rig.world().down = down;
        rig.world().forbidden = forbidden;
        rig.refresh().await;
    }
    assert_eq!(rig.entry("github").await["state"], "connected");
}

#[tokio::test]
async fn a_token_that_a_service_repeats_is_not_in_an_error_of_the_inbox() {
    let mut rig = rig().await;
    rig.connect_jira(GOOD).await;
    rig.world().echo_token = true;
    let errors = rig.refresh().await;
    assert!(errors[0].contains("no field"), "{errors:?}");
    let entry = rig.entry("jira").await;
    assert!(
        !format!("{errors:?}{entry}").contains(GOOD),
        "{errors:?} {entry}"
    );
}

/// The late token lands over a newer one, which Core does not keep to store it again.
#[tokio::test]
async fn a_late_token_over_a_newer_one_is_not_shown_as_the_newer_account() {
    let mut rig = rig().await;
    let late = Duration::from_millis(2000);
    *rig.keychain.slow_next_set.lock().unwrap() = Some(late);
    rig.err(
        "connectors.connect",
        json!({"name": "github", "token": GOOD}),
    )
    .await;
    assert_eq!(rig.connect("github", NEWER).await["state"], "connected");
    tokio::time::sleep(late).await;
    assert_eq!(rig.token("github").as_deref(), Some(GOOD));
    let entry = rig.entry("github").await;
    assert_eq!(entry["state"], "unchecked", "{entry}");
    assert_eq!(entry.get("account"), None);
}

#[tokio::test]
async fn a_disconnect_before_a_late_token_leaves_none() {
    let mut rig = rig().await;
    rig.connect("github", GOOD).await;
    let late = Duration::from_millis(2000);
    *rig.keychain.slow_next_set.lock().unwrap() = Some(late);
    rig.err(
        "connectors.connect",
        json!({"name": "github", "token": NEWER}),
    )
    .await;
    rig.ok("connectors.disconnect", json!({"name": "github"}))
        .await;
    tokio::time::sleep(late).await;
    assert_eq!(rig.token("github"), None);
    assert_eq!(rig.entry("github").await["state"], "not_set");
}

const SERVER: &str = "https://yum.example.com";
const SHARED: &str = "Agents need a token of their own.";
const SAME_PERSON: &str = "Runs that agents start count as yours: they appear in your Inbox, \
     and you may not be able to approve them.";
const LOGINS: [&str; 2] = ["yumdrake", "yumdrake_agents"];

impl Rig {
    async fn connect_yumdrake(&mut self, name: &str, token: &str) -> Value {
        let params = json!({"name": name, "site": SERVER, "token": token});
        self.ok("connectors.connect", params).await
    }

    /// The token a connector stores, without the server it was given for.
    fn yumdrake_token(&self, name: &str) -> Option<String> {
        let stored = self.token(name)?;
        stored.split_once(' ').map(|(_, token)| token.to_string())
    }

    fn sent_to(&self, part: &str) -> Vec<(String, String)> {
        let sent = self.services.sent.lock().unwrap();
        sent.iter()
            .filter(|(url, _)| url.contains(part))
            .cloned()
            .collect()
    }
}

#[tokio::test]
async fn both_yumdrake_logins_are_checked_and_kept_apart() {
    let mut rig = rig().await;
    for name in LOGINS {
        assert_eq!(rig.entry(name).await["state"], "not_set");
    }
    let params = json!({"name": "yumdrake_agents",
        "site": "https://Yum.example.com/cli?x=1", "token": NEWER});
    let agents = rig.ok("connectors.connect", params).await;
    assert_eq!(agents["state"], "connected", "{agents}");
    assert_eq!(agents["account"], "Agents bot");
    assert_eq!(agents["place"], "yum.example.com");
    assert_eq!(agents["access"], "changes");
    assert_eq!(rig.settings().await["yumdrake_url"], SERVER);
    assert_eq!(rig.settings().await["enabled_sources"], json!([]));
    assert_eq!(rig.entry("yumdrake").await["state"], "not_set");

    let own = rig.connect("yumdrake", GOOD).await;
    assert_eq!(own["state"], "connected", "{own}");
    assert_eq!(own["account"], "Ann Example");
    assert_eq!(own["access"], "read_only");
    assert_eq!(own.get("note"), None);
    assert_eq!(rig.entry("yumdrake_agents").await.get("note"), None);
    assert_eq!(rig.settings().await["enabled_sources"], json!(["yumdrake"]));
    assert_eq!(rig.yumdrake_token("yumdrake").as_deref(), Some(GOOD));
    assert_eq!(
        rig.yumdrake_token("yumdrake_agents").as_deref(),
        Some(NEWER)
    );

    let entry = rig
        .ok("connectors.disconnect", json!({"name": "yumdrake"}))
        .await;
    assert_eq!(entry["state"], "not_set", "{entry}");
    assert_eq!(rig.settings().await["enabled_sources"], json!([]));
    assert_eq!(rig.settings().await["yumdrake_url"], SERVER);
    assert_eq!(rig.entry("yumdrake_agents").await, agents);
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.ok("connectors.disconnect", json!({"name": "yumdrake_agents"}))
        .await;
    assert_eq!(rig.entry("yumdrake").await["state"], "connected");
    assert_eq!(rig.settings().await["enabled_sources"], json!(["yumdrake"]));
}

#[tokio::test]
async fn the_same_token_for_both_is_refused() {
    for [first, second] in [LOGINS, [LOGINS[1], LOGINS[0]]] {
        let mut rig = rig().await;
        rig.connect_yumdrake(first, GOOD).await;
        let settings = rig.settings().await;
        let params = json!({"name": second, "token": GOOD});
        let mut unchecked = params.clone();
        unchecked["unchecked"] = json!(true);
        for (method, params) in [
            ("connectors.connect", params.clone()),
            ("connectors.connect", unchecked),
            ("connectors.set_token", params.clone()),
        ] {
            let error = rig.err(method, params).await;
            assert_eq!(error["code"], -32011, "{method}: {error}");
            assert_eq!(error["data"]["field"], "token");
            assert_eq!(error["message"], SHARED);
        }
        assert_eq!(rig.token(second), None);
        assert_eq!(rig.settings().await, settings);
        assert_eq!(rig.entry(second).await["state"], "not_set");
    }
    let mut rig = rig().await;
    rig.world().one_token_id = true;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    let params = json!({"name": "yumdrake_agents", "token": NEWER});
    let error = rig.err("connectors.connect", params).await;
    assert_eq!(error["message"], SHARED, "{error}");
    assert_eq!(rig.token("yumdrake_agents"), None);
}

#[tokio::test]
async fn another_token_of_the_same_person_is_taken_with_a_note() {
    let mut rig = rig().await;
    rig.world().same_person = true;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    let agents = rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    assert_eq!(agents["state"], "connected", "{agents}");
    assert_eq!(agents["note"], SAME_PERSON);
    assert_eq!(agents.get("problem"), None);
    assert_eq!(rig.entry("yumdrake").await.get("note"), None);
}

#[tokio::test]
async fn a_new_address_needs_the_token_again() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    for name in LOGINS {
        let params = json!({"name": name, "site": "other.example.com"});
        let error = rig.err("connectors.connect", params).await;
        assert_eq!(error["code"], -32011, "{error}");
        assert_eq!(error["data"]["field"], "token");
    }
    assert!(rig.sent_to("other.example.com").is_empty());
    assert_eq!(rig.settings().await["yumdrake_url"], SERVER);

    let asked = rig.services.requests.load(Ordering::SeqCst);
    let change = json!({"settings": {"yumdrake_url": "https://moved.example.com"}});
    rig.ok("settings.save", change).await;
    for name in LOGINS {
        assert_eq!(rig.entry(name).await["state"], "unchecked", "{name}");
        assert_eq!(rig.entry(name).await.get("account"), None);
        let entry = rig.ok("connectors.check", json!({"name": name})).await;
        assert_eq!(entry["state"], "unchecked", "{entry}");
        assert!(entry["problem"].as_str().unwrap().contains("again"));
        let error = rig.err("connectors.connect", json!({"name": name})).await;
        assert_eq!(error["data"]["field"], "token", "{error}");
    }
    let errors = rig.refresh().await;
    assert!(errors[0].starts_with("Yumdrake: "), "{errors:?}");
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), asked);

    // Entering one of them again brings only that one to the new address.
    let entry = rig.connect("yumdrake", GOOD).await;
    assert_eq!(entry["state"], "connected", "{entry}");
    rig.ok("connectors.check", json!({"name": "yumdrake_agents"}))
        .await;
    let moved = rig.sent_to("moved.example.com");
    assert!(moved.iter().all(|(_, token)| token == GOOD), "{moved:?}");
}

#[tokio::test]
async fn a_new_address_given_with_one_token_leaves_the_other_unused() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    let params = json!({"name": "yumdrake", "site": "other.example.com", "token": GOOD});
    rig.ok("connectors.connect", params).await;
    let agents = rig.entry("yumdrake_agents").await;
    assert_eq!(agents["state"], "unchecked", "{agents}");
    rig.ok("connectors.check", json!({"name": "yumdrake_agents"}))
        .await;
    let other = rig.sent_to("other.example.com");
    assert!(other.iter().all(|(_, token)| token == GOOD), "{other:?}");
}

#[tokio::test]
async fn an_address_that_would_show_the_token_is_not_asked() {
    let mut rig = rig().await;
    for params in [
        json!({"name": "yumdrake", "token": GOOD}),
        json!({"name": "yumdrake", "token": GOOD, "site": "http://yum.example.com"}),
    ] {
        let error = rig.err("connectors.connect", params.clone()).await;
        assert_eq!(error["code"], -32011, "{params}: {error}");
        assert_eq!(error["data"]["field"], "site", "{params}");
    }
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_token_without_view_logs_is_incomplete() {
    let mut rig = rig().await;
    rig.world().no_logs = true;
    let entry = rig.connect_yumdrake("yumdrake", GOOD).await;
    assert_eq!(entry["state"], "incomplete", "{entry}");
    assert_eq!(entry["missing"], json!(["view_logs"]));
    let agents = rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    assert_eq!(agents["state"], "connected", "{agents}");
}

/// Also for a token that was saved from the command line, which nothing has named yet.
#[tokio::test]
async fn a_poll_asks_who_the_token_is_and_lists_their_own_runs() {
    let mut rig = rig().await;
    let change = json!({"settings": {"yumdrake_url": SERVER, "enabled_sources": ["yumdrake"]}});
    rig.ok("settings.save", change).await;
    rig.ok(
        "connectors.set_token",
        json!({"name": "yumdrake", "token": GOOD}),
    )
    .await;
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), 0);
    assert_eq!(rig.refresh().await, Vec::<String>::new());
    let entry = rig.entry("yumdrake").await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry["account"], "Ann Example");
    let items = rig.ok("inbox.list", json!({})).await;
    let ids: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["external_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["yum.example.com/7/4812"]);
}

#[tokio::test]
async fn a_refused_agents_token_is_told_once() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    rig.events().await;
    rig.world().revoked.insert(NEWER.into());
    for _ in 0..2 {
        let entry = rig
            .ok("connectors.check", json!({"name": "yumdrake_agents"}))
            .await;
        assert_eq!(entry["state"], "refused", "{entry}");
    }
    let notices = rig.notices().await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["connector"], "yumdrake_agents");
}

/// 401 says the token is wrong; 403 has Yumdrake's own reason.
#[tokio::test]
async fn a_403_of_yumdrake_shows_its_own_message() {
    let mut rig = rig().await;
    let said = "your account is disabled ([token])";
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.world().disabled = true;
    let entry = rig
        .ok("connectors.check", json!({"name": "yumdrake"}))
        .await;
    assert_eq!(entry["state"], "refused", "{entry}");
    assert_eq!(entry["problem"], said);
    let params = json!({"name": "yumdrake_agents", "token": NEWER});
    let error = rig.err("connectors.connect", params).await;
    assert_eq!(error["data"]["field"], "token", "{error}");
    assert_eq!(error["message"], said);
    rig.world().disabled = false;
    rig.world().revoked.insert(GOOD.into());
    let entry = rig
        .ok("connectors.check", json!({"name": "yumdrake"}))
        .await;
    assert_eq!(entry["problem"], "Yumdrake no longer accepts this token.");
}

#[tokio::test]
async fn the_notice_of_a_refused_token_names_the_login() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    rig.connect_yumdrake("yumdrake_agents", NEWER).await;
    rig.events().await;
    rig.world().revoked.extend([GOOD.into(), NEWER.into()]);
    for name in LOGINS {
        rig.ok("connectors.check", json!({"name": name})).await;
    }
    let notices = rig.notices().await;
    let titles: Vec<&str> = notices
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Yumdrake's Inbox login is not connected any more",
            "Yumdrake's agents' login is not connected any more",
        ]
    );
}

#[tokio::test]
async fn a_token_saved_before_any_server_is_told_apart_from_one_of_another_server() {
    let mut rig = rig().await;
    let sentence = "Enter the token again: it was saved before a server was set.";
    let params = json!({"name": "yumdrake", "token": GOOD});
    rig.ok("connectors.set_token", params).await;
    let change = json!({"settings": {"yumdrake_url": SERVER}});
    rig.ok("settings.save", change).await;
    let entry = rig
        .ok("connectors.check", json!({"name": "yumdrake"}))
        .await;
    assert_eq!(entry["problem"], sentence, "{entry}");
    let error = rig
        .err("connectors.connect", json!({"name": "yumdrake"}))
        .await;
    assert_eq!(error["message"], sentence, "{error}");
    assert_eq!(rig.services.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn settings_save_stores_the_server_as_it_is_asked() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    let same = "HTTPS://Dana:made-up-password@Yum.Example.com:443/cli";
    let change = json!({"settings": {"yumdrake_url": same}});
    rig.ok("settings.save", change).await;
    assert_eq!(rig.settings().await["yumdrake_url"], SERVER);
    assert_eq!(rig.entry("yumdrake").await["state"], "connected");
    for unreadable in ["http://yum.example.com", "yum example.com"] {
        let change = json!({"settings": {"yumdrake_url": unreadable}});
        let error = rig.err("settings.save", change).await;
        assert_eq!(error["code"], -32602, "{unreadable}: {error}");
        assert_eq!(rig.settings().await["yumdrake_url"], SERVER);
    }
    let change = json!({"settings": {"yumdrake_url": "  "}});
    rig.ok("settings.save", change).await;
    assert_eq!(rig.settings().await["yumdrake_url"], "");
}

#[tokio::test]
async fn polls_answered_by_a_gateway_refuse_nothing() {
    for status in [302, 401, 403, 404] {
        let mut rig = rig().await;
        rig.connect_yumdrake("yumdrake", GOOD).await;
        rig.events().await;
        rig.world().gateway = Some(status);
        for _ in 0..3 {
            rig.refresh().await;
        }
        let entry = rig.entry("yumdrake").await;
        assert_eq!(entry["state"], "unreachable", "{status}: {entry}");
        assert!(rig.notices().await.is_empty(), "{status}");
        // In the form it is the address that is refused.
        let params = json!({"name": "yumdrake", "site": SERVER, "token": GOOD});
        let answer = rig.call("connectors.connect", params).await;
        assert_eq!(answer["error"]["data"]["field"], "site", "{answer}");
        let said = "This address is not a Yumdrake server.";
        assert_eq!(answer["error"]["message"], said, "{answer}");
    }
}

#[tokio::test]
async fn a_gateway_does_not_refuse_a_token_that_nothing_has_named_yet() {
    let mut rig = rig().await;
    rig.connect_yumdrake("yumdrake", GOOD).await;
    // Saved anew without a check, as from the command line: the poll first asks whose it is.
    let token = json!({"name": "yumdrake", "token": GOOD});
    rig.ok("connectors.set_token", token).await;
    rig.events().await;
    rig.world().gateway = Some(404);
    let errors = rig.refresh().await;
    assert!(
        errors[0].starts_with("Yumdrake cannot be reached"),
        "{errors:?}"
    );
    let entry = rig.entry("yumdrake").await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
    assert!(rig.notices().await.is_empty());
}

#[tokio::test]
async fn saving_without_a_token_leaves_a_source_that_is_off_off() {
    for name in ["yumdrake", "jira"] {
        let mut rig = rig().await;
        match name {
            "jira" => {
                rig.connect_jira(GOOD).await;
            }
            _ => {
                rig.connect_yumdrake(name, GOOD).await;
            }
        }
        let off = json!({"settings": {"enabled_sources": []}});
        rig.ok("settings.save", off).await;
        // Edit, then Save with nothing typed: a check of the saved login.
        rig.ok("connectors.connect", json!({"name": name})).await;
        assert_eq!(rig.settings().await["enabled_sources"], json!([]), "{name}");
        match name {
            "jira" => {
                rig.connect_jira(GOOD).await;
            }
            _ => {
                rig.connect_yumdrake(name, GOOD).await;
            }
        }
        assert_eq!(rig.settings().await["enabled_sources"], json!([name]));
    }
}

#[tokio::test]
async fn the_amount_must_be_a_number_from_zero() {
    let mut rig = rig().await;
    let amount = |value: Value| json!({"settings": {"aws": {"cost_min_usd": value}}});
    for good in [json!(0), json!(2.5)] {
        rig.ok("settings.save", amount(good.clone())).await;
        let stored = rig.settings().await["aws"]["cost_min_usd"].clone();
        assert_eq!(stored.as_f64(), good.as_f64());
    }
    for bad in [json!(-1), json!(-0.01), json!(null), json!("NaN")] {
        let error = rig.err("settings.save", amount(bad.clone())).await;
        assert_eq!(error["code"], -32602, "{bad}: {error}");
    }
    // JSON has no such numbers; a caller inside Core does.
    let engine = rig.core.as_ref().unwrap().engine.clone();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut settings = switchyard_proto::Settings::default();
        settings.aws.cost_min_usd = bad;
        let sent = vec!["aws".into()];
        let call = Call::SettingsSave(Box::new(SaveSettingsParams { settings, sent }));
        let error = engine.call(&Scope::Local, call).await.unwrap_err();
        assert_eq!(error.code, -32602, "{bad}: {}", error.message);
    }
    assert_eq!(rig.settings().await["aws"]["cost_min_usd"], 2.5);
}

/// AWS has no token: nothing said of it may reach another login's.
#[tokio::test]
async fn aws_takes_no_token_and_touches_no_other() {
    let mut rig = rig().await;
    rig.connect("onepassword", GOOD).await;
    let token = json!({"name": "aws", "token": NEWER});
    for method in ["connectors.set_token", "connectors.connect"] {
        let error = rig.err(method, token.clone()).await;
        assert_eq!(error["code"], -32602, "{method}: {error}");
    }
    // Without a profile there is nothing to connect with, and nothing to check or undo.
    let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
    assert_eq!(error["code"], -32011, "{error}");
    for method in ["connectors.check", "connectors.disconnect"] {
        let entry = rig.ok(method, json!({"name": "aws"})).await;
        assert_eq!(entry["state"], "not_set", "{method}: {entry}");
    }
    assert_eq!(rig.token("op-service-account").as_deref(), Some(GOOD));
    assert_eq!(rig.entry("onepassword").await["state"], "connected");
    assert_eq!(
        rig.ok("aws.profiles", json!({})).await["profiles"],
        json!([])
    );
    let ping = rig.ok("system.ping", Value::Null).await;
    let capabilities = ping["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("aws_inbox")), "{ping}");
}
