//! The servers of an agent: the list, the keys the owner accepts, and who gets a password.
//! The key store is a stand-in in memory.

mod common;
use common::direct::{error, id_of, notices, rig_on, RemoteHost, Rig, Services, Yard};
use common::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::Duration;
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::{error_code, Session, SessionState};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};

const PASSWORD: &str = "server-password-9d4b";
const OTHER_PASSWORD: &str = "server-password-after-3f71";
const PROMPT: &str = "deploy@db1.internal's password: ";
/// The key of the design's "Facts", and its fingerprint as `ssh` shows it.
const KEY_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIELajWiqnTmqoJmHWch79Clwd75crDhOHYVz2PbFWZDx";
const PRINT_A: &str = "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0";
const KEY_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

const REFUSED: i64 = error_code::CREDENTIALS_UNAVAILABLE;

#[derive(Default)]
struct Keychain {
    entries: Mutex<HashMap<(String, String), Secret>>,
    broken: AtomicBool,
    /// Milliseconds the next writes, reads or deletions take.
    slow_set: AtomicU64,
    slow_get: AtomicU64,
    /// The next writes store and then do not answer for this long: what a stop of Core
    /// between a write and the row leaves.
    stuck_after_set: AtomicU64,
    /// Nothing can be deleted.
    keeps: AtomicBool,
}

fn wait(slow: &AtomicU64) {
    std::thread::sleep(Duration::from_millis(slow.load(Ordering::SeqCst)));
}

impl Keychain {
    fn check(&self) -> Result<(), KeychainError> {
        match self.broken.load(Ordering::SeqCst) {
            true => Err(KeychainError("the key store is locked".into())),
            false => Ok(()),
        }
    }

    fn server_entries(&self) -> Vec<(String, String)> {
        let entries = self.entries.lock().unwrap();
        let mut all: Vec<(String, String)> = entries
            .iter()
            .filter(|((service, _), _)| service == "switchyard-server")
            .map(|((_, account), value)| (account.clone(), value.expose().to_string()))
            .collect();
        all.sort();
        all
    }
}

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        wait(&self.slow_get);
        self.check()?;
        let key = (service.to_string(), account.to_string());
        Ok(self.entries.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        wait(&self.slow_set);
        self.check()?;
        let key = (service.to_string(), account.to_string());
        self.entries.lock().unwrap().insert(key, value.clone());
        wait(&self.stuck_after_set);
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        self.check()?;
        if self.keeps.load(Ordering::SeqCst) {
            return Err(KeychainError("the entry cannot be deleted".into()));
        }
        let key = (service.to_string(), account.to_string());
        self.entries.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Err(std::io::Error::other("no commands here"))
    }
}

/// Everything Core logged in this test file, of all tests.
fn log() -> Arc<Mutex<Vec<u8>>> {
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    static SET: Once = Once::new();
    let log = LOG.get_or_init(Default::default).clone();
    let into = log.clone();
    SET.call_once(move || {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || Sink(into.clone()))
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
    log
}

struct World {
    rig: Rig,
    keychain: Arc<Keychain>,
    /// The runs that keep agents running.
    yards: Vec<Yard>,
}

async fn world() -> World {
    world_with(|_| {}).await
}

async fn world_with(tweak: impl FnOnce(&mut CoreConfig)) -> World {
    log();
    let keychain = Arc::new(Keychain::default());
    let broker = Broker::new(Arc::new(NoCommands))
        .with_platform(Platform::MacOs)
        .with_keychain(keychain.clone());
    let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
    let services: Services = (Arc::new(broker), Arc::new(http));
    World {
        rig: rig_on(tweak, Some(services)).await,
        keychain,
        yards: Vec::new(),
    }
}

fn server(name: &str) -> Value {
    json!({"name": name, "protocol": "ssh", "address": "db1.internal", "user": "deploy",
        "auth": "password"})
}

/// `server(name)` with other fields, or one to change.
fn with(mut server: Value, extra: Value) -> Value {
    let all = server.as_object_mut().unwrap();
    all.extend(extra.as_object().unwrap().clone());
    server
}

fn keyed(name: &str) -> Value {
    with(
        server(name),
        json!({"auth": "key_file", "key_file": "~/.ssh/id_deploy"}),
    )
}

fn attempt() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{:032x}", NEXT.fetch_add(1, Ordering::SeqCst))
}

fn names(servers: &Value) -> Vec<&str> {
    let list = servers["servers"].as_array().unwrap();
    list.iter().map(|s| s["name"].as_str().unwrap()).collect()
}

fn named<'a>(servers: &'a Value, name: &str) -> &'a Value {
    let list = servers["servers"].as_array().unwrap();
    list.iter().find(|s| s["name"] == name).unwrap()
}

impl World {
    /// An agent that is running.
    async fn agent(&mut self) -> String {
        let id = id_of(&self.rig.scratch(json!({})).await);
        self.yards.push(self.rig.yard(&id).await);
        self.rig
            .wait_for(&id, "running", |s| {
                s["state"] == "running" || s["state"] == "waiting_on_me"
            })
            .await;
        id
    }

    fn set_state(&self, id: &str, state: SessionState) {
        let store = self.rig.store();
        let mut session: Session = store.get_session(id).unwrap().unwrap();
        session.state = state;
        store.upsert_session(&session).unwrap();
    }

    async fn list(&mut self, session: &str) -> Value {
        self.rig
            .ok("servers.list", json!({"session_id": session}))
            .await
    }

    async fn first(&mut self, session: &str) -> Value {
        self.list(session).await["servers"][0].clone()
    }

    async fn save(&mut self, session: &str, server: Value, secret: Option<&str>) -> Value {
        let mut params = json!({"session_id": session, "server": server});
        if let Some(secret) = secret {
            params["secret"] = json!(secret);
        }
        self.rig.ok("servers.save", params).await
    }

    /// Saves and answers the server's id.
    async fn add(&mut self, session: &str, server: Value, secret: Option<&str>) -> String {
        let name = server["name"].as_str().unwrap().to_string();
        let all = self.save(session, server, secret).await;
        named(&all, &name)["id"].as_str().unwrap().to_string()
    }

    /// The whole error of a call.
    async fn failure(&mut self, method: &str, params: Value) -> Value {
        let answer = self.rig.client.call(1, method, params).await;
        assert!(answer.get("error").is_some(), "{method}: {answer}");
        answer["error"].clone()
    }

    async fn revision(&mut self, session: &str, id: &str) -> u64 {
        let all = self.list(session).await;
        let list = all["servers"].as_array().unwrap();
        let server = list.iter().find(|s| s["id"] == id);
        server.map_or(1, |s| s["revision"].as_u64().unwrap())
    }

    /// `servers.host_key` as the helper of `ssh` sends it.
    async fn offer(&mut self, session: &str, id: &str, attempt: &str, key: &str) -> Value {
        let revision = self.revision(session, id).await;
        let params = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt, "asked": "[db1.internal]:22", "key_type": "ssh-ed25519",
            "key": key});
        self.rig.ok("servers.host_key", params).await
    }

    async fn accept(&mut self, session: &str, id: &str, fingerprint: &str) -> Value {
        let params = json!({"session_id": session, "id": id, "fingerprint": fingerprint});
        self.rig.ok("servers.accept_key", params).await
    }

    /// Offers key A and accepts it.
    async fn trust(&mut self, session: &str, id: &str) {
        self.offer(session, id, &attempt(), KEY_A).await;
        self.accept(session, id, PRINT_A).await;
    }

    /// A server with a password whose key A the owner accepted.
    async fn trusted(&mut self, session: &str, name: &str) -> String {
        let id = self.add(session, server(name), Some(PASSWORD)).await;
        self.trust(session, &id).await;
        id
    }

    /// `servers.secret`: the secret, or the code it is refused with.
    async fn ask(
        &mut self,
        session: &str,
        id: &str,
        attempt: &str,
        prompt: &str,
    ) -> Result<String, i64> {
        let revision = self.revision(session, id).await;
        let params = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt, "prompt": prompt});
        let answer = self.rig.client.call(1, "servers.secret", params).await;
        match answer.get("error") {
            Some(_) => Err(error(&answer).0),
            None => Ok(answer["result"]["secret"].as_str().unwrap().to_string()),
        }
    }

    /// A connection as `yard` makes it: the key, then the question.
    async fn login(&mut self, session: &str, id: &str, prompt: &str) -> Result<String, i64> {
        let attempt = attempt();
        self.offer(session, id, &attempt, KEY_A).await;
        self.ask(session, id, &attempt, prompt).await
    }

    /// `servers.result` of one attempt, with the revision the server has now; answers
    /// `logged_in`.
    async fn ended(
        &mut self,
        session: &str,
        id: &str,
        attempt: &str,
        outcome: &str,
        detail: Option<&str>,
    ) -> bool {
        let revision = self.revision(session, id).await;
        let mut params = json!({"session_id": session, "id": id, "attempt": attempt,
            "revision": revision, "outcome": outcome});
        if let Some(detail) = detail {
            params["detail"] = json!(detail);
        }
        let answer = self.rig.ok("servers.result", params).await;
        answer["logged_in"].as_bool().unwrap()
    }

    /// An attempt that got the password; answers its id.
    async fn given(&mut self, session: &str, id: &str) -> String {
        let attempt = attempt();
        self.offer(session, id, &attempt, KEY_A).await;
        let got = self.ask(session, id, &attempt, PROMPT).await;
        assert_eq!(got, Ok(PASSWORD.into()));
        attempt
    }

    /// The end of a login that asked for nothing.
    async fn result(&mut self, session: &str, id: &str, outcome: &str, detail: Option<&str>) {
        self.ended(session, id, &attempt(), outcome, detail).await;
    }

    /// A login that got the password and worked.
    async fn worked(&mut self, session: &str, id: &str) {
        let attempt = self.given(session, id).await;
        self.ended(session, id, &attempt, "ok", None).await;
    }

    /// A refusal of a login that asked for nothing, after the key was seen.
    async fn refused_without_question(&mut self, session: &str, id: &str) {
        let attempt = attempt();
        self.offer(session, id, &attempt, KEY_A).await;
        self.ended(session, id, &attempt, "refused", None).await;
    }

    /// A login that got the password and was refused by the server.
    async fn refused_login(&mut self, session: &str, id: &str) {
        let attempt = attempt();
        self.offer(session, id, &attempt, KEY_A).await;
        assert!(self.ask(session, id, &attempt, PROMPT).await.is_ok());
        self.ended(session, id, &attempt, "refused", None).await;
    }

    /// A second app or agent, for calls that run beside the first.
    async fn other_client(&self) -> Client {
        Client::connect(&self.rig.cfg.socket_path).await
    }

    async fn listener(&self) -> Client {
        let mut listener = Client::connect(&self.rig.cfg.socket_path).await;
        listener.call(1, "events.subscribe", json!({})).await;
        listener
    }
}

// ---- who gets a secret ----

#[tokio::test]
async fn a_secret_needs_a_running_agent_an_accepted_key_and_the_right_question() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;

    // No key accepted: none offered, then one offered.
    assert_eq!(w.ask(&s, &id, &attempt(), PROMPT).await, Err(REFUSED));
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));
    w.accept(&s, &id, PRINT_A).await;
    for prompt in [
        PROMPT,
        "u@h's password: ",
        "Password:",
        "(u@h) Password: ",
        "PASSWORD:   ",
    ] {
        let got = w.login(&s, &id, prompt).await;
        assert_eq!(got, Ok(PASSWORD.into()), "{prompt}");
    }
    for prompt in [
        "Verification code:",
        "Are you sure you want to continue connecting (yes/no)?",
        "Enter passphrase for key '/k': ",
        "Enter passphrase for password:",
        "password: then more",
        "rdp",
        "",
    ] {
        assert_eq!(w.login(&s, &id, prompt).await, Err(REFUSED), "{prompt:?}");
    }

    // A key file is asked for its passphrase and nothing else.
    let key = w.add(&s, keyed("keyed"), Some(OTHER_PASSWORD)).await;
    w.trust(&s, &key).await;
    let got = w.login(&s, &key, "Enter passphrase for key '/k': ").await;
    assert_eq!(got, Ok(OTHER_PASSWORD.into()));
    assert_eq!(w.login(&s, &key, PROMPT).await, Err(REFUSED));

    // RDP asks for exactly "rdp".
    let desk = with(server("desk"), json!({"protocol": "rdp"}));
    let desk = w.add(&s, desk, Some(PASSWORD)).await;
    w.trust(&s, &desk).await;
    assert_eq!(w.login(&s, &desk, "rdp").await, Ok(PASSWORD.into()));
    assert_eq!(w.login(&s, &desk, "Password:").await, Err(REFUSED));

    // "My own SSH setup" has none, and a server without a stored one gives none.
    let own = w
        .add(&s, with(server("own"), json!({"auth": "own"})), None)
        .await;
    w.trust(&s, &own).await;
    assert_eq!(w.login(&s, &own, PROMPT).await, Err(REFUSED));
    let empty = w.add(&s, server("empty"), None).await;
    w.trust(&s, &empty).await;
    assert_eq!(w.login(&s, &empty, PROMPT).await, Err(REFUSED));

    // The agent has to be running.
    for state in [
        SessionState::Review,
        SessionState::Failed,
        SessionState::Done,
    ] {
        w.set_state(&s, state);
        assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED), "{state:?}");
    }
    w.set_state(&s, SessionState::WaitingOnMe);
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));

    let unknown = w.ask(&s, "nothing", &attempt(), PROMPT).await;
    assert_eq!(unknown, Err(error_code::NOT_FOUND));
}

#[tokio::test]
async fn a_secret_needs_the_accepted_key_in_the_same_attempt() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let other = w.trusted(&s, "db2").await;

    // No key in this attempt, as for a jump host that asks first.
    let first = attempt();
    assert_eq!(w.ask(&s, &id, &first, PROMPT).await, Err(REFUSED));
    // A program that only asks which key to expect has shown none.
    let params = json!({"session_id": s, "id": id, "revision": 1, "attempt": first,
        "asked": "db1.internal"});
    w.rig.ok("servers.host_key", params).await;
    assert_eq!(w.ask(&s, &id, &first, PROMPT).await, Err(REFUSED));
    // The key of another attempt, or of another server.
    w.offer(&s, &id, &attempt(), KEY_A).await;
    assert_eq!(w.ask(&s, &id, &first, PROMPT).await, Err(REFUSED));
    w.offer(&s, &other, &first, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &first, PROMPT).await, Err(REFUSED));
    // A key that is not the accepted one, also after the accepted one.
    let second = attempt();
    w.offer(&s, &id, &second, KEY_B).await;
    assert_eq!(w.ask(&s, &id, &second, PROMPT).await, Err(REFUSED));
    w.offer(&s, &id, &second, KEY_A).await;
    w.offer(&s, &id, &second, KEY_B).await;
    assert_eq!(w.ask(&s, &id, &second, PROMPT).await, Err(REFUSED));
}

#[tokio::test]
async fn an_attempt_gets_the_secret_once() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let once = attempt();
    w.offer(&s, &id, &once, KEY_A).await;
    // A question that is not answered uses nothing up.
    assert_eq!(w.ask(&s, &id, &once, "Code:").await, Err(REFUSED));
    assert_eq!(w.ask(&s, &id, &once, PROMPT).await, Ok(PASSWORD.into()));
    assert_eq!(w.ask(&s, &id, &once, PROMPT).await, Err(REFUSED));
    w.offer(&s, &id, &once, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &once, PROMPT).await, Err(REFUSED));
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn an_attempt_grows_old() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let (soon, late) = (attempt(), attempt());
    w.offer(&s, &id, &soon, KEY_A).await;
    w.offer(&s, &id, &late, KEY_A).await;
    w.rig.cfg.clock_ahead.fetch_add(50, Ordering::SeqCst);
    assert_eq!(w.ask(&s, &id, &soon, PROMPT).await, Ok(PASSWORD.into()));
    // Offering the key again does not make the attempt young.
    w.offer(&s, &id, &late, KEY_A).await;
    w.rig.cfg.clock_ahead.fetch_add(11, Ordering::SeqCst);
    assert_eq!(w.ask(&s, &id, &late, PROMPT).await, Err(REFUSED));
}

#[tokio::test]
async fn an_attempt_does_not_outlive_a_change_of_the_server() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let open = attempt();
    w.offer(&s, &id, &open, KEY_A).await;
    let moved = with(server("db1"), json!({"id": id, "user": "root"}));
    w.save(&s, moved, None).await;
    assert_eq!(w.ask(&s, &id, &open, PROMPT).await, Err(REFUSED));
}

#[tokio::test]
async fn after_a_refusal_nobody_gets_the_secret_until_the_owner_acts() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    w.refused_login(&s, &id).await;
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "needs_you");
    assert_eq!(shown["problem"]["kind"], "refused");
    assert_eq!(shown["problem"]["text"], "The server refused the password.");
    for _ in 0..10 {
        assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));
    }
    // Nothing that is not the owner's act ends it.
    for outcome in ["refused", "unreachable", "failed", "a_word_of_tomorrow"] {
        w.result(&s, &id, outcome, None).await;
        assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED), "{outcome}");
        assert_eq!(w.first(&s).await["problem"]["kind"], "refused", "{outcome}");
    }
    // A changed key that the owner accepts does not end it either.
    w.offer(&s, &id, &attempt(), KEY_B).await;
    let changed = w.first(&s).await["host_key"]["offered"]["fingerprint"].clone();
    w.accept(&s, &id, changed.as_str().unwrap()).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
    let now = attempt();
    w.offer(&s, &id, &now, KEY_B).await;
    assert_eq!(w.ask(&s, &id, &now, PROMPT).await, Err(REFUSED));
    // Nor a new name.
    let renamed = with(server("db9"), json!({"id": id}));
    w.save(&s, renamed.clone(), None).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "refused");

    // A new password does.
    w.save(&s, renamed, Some(OTHER_PASSWORD)).await;
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "new");
    assert_eq!(shown.get("problem"), None, "{shown}");
    let now = attempt();
    w.offer(&s, &id, &now, KEY_B).await;
    let got = w.ask(&s, &id, &now, PROMPT).await;
    assert_eq!(got, Ok(OTHER_PASSWORD.into()));
}

#[tokio::test]
async fn a_withheld_secret_is_no_refusal() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    // `ssh` reads "Permission denied" whatever the reason was that it got no password.
    let no_key = (attempt(), PROMPT, false);
    let wrong_question = (attempt(), "Verification code:", true);
    for (attempt, prompt, offer) in [no_key, wrong_question] {
        if offer {
            w.offer(&s, &id, &attempt, KEY_A).await;
        }
        assert_eq!(w.ask(&s, &id, &attempt, prompt).await, Err(REFUSED));
        w.ended(&s, &id, &attempt, "refused", None).await;
        let shown = w.first(&s).await;
        assert_eq!(shown["problem"]["kind"], "failed", "{prompt}: {shown}");
        assert_eq!(shown["state"], "unreachable");
        assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
    }

    // A key store that cannot be read is said as what it is.
    let mut listener = w.listener().await;
    w.keychain.broken.store(true, Ordering::SeqCst);
    let locked = attempt();
    w.offer(&s, &id, &locked, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &locked, PROMPT).await, Err(REFUSED));
    let said = notices(&mut listener, "credential_unavailable", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    w.ended(&s, &id, &locked, "refused", None).await;
    let problem = w.first(&s).await["problem"].clone();
    assert_eq!(problem["kind"], "failed", "{problem}");
    assert_eq!(
        problem["text"],
        "The password could not be read from Keychain."
    );
    w.keychain.broken.store(false, Ordering::SeqCst);
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn a_refusal_counts_only_for_its_attempt() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    // The secret went out in one attempt; a "refused" of another says nothing of it.
    let given = attempt();
    w.offer(&s, &id, &given, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &given, PROMPT).await, Ok(PASSWORD.into()));
    w.ended(&s, &id, &attempt(), "refused", None).await;
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
    // A second question in the attempt is not answered, and the refusal still counts.
    assert_eq!(w.ask(&s, &id, &given, PROMPT).await, Err(REFUSED));
    w.ended(&s, &id, &given, "refused", None).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));

    // A login that needs no secret is refused by the server alone.
    let own = w
        .add(&s, with(server("own"), json!({"auth": "own"})), None)
        .await;
    w.trust(&s, &own).await;
    w.result(&s, &own, "refused", None).await;
    let all = w.list(&s).await;
    assert_eq!(
        named(&all, "own")["problem"]["kind"],
        "failed",
        "no key was seen"
    );
    w.refused_without_question(&s, &own).await;
    let all = w.list(&s).await;
    assert_eq!(named(&all, "own")["problem"]["kind"], "refused");
}

#[tokio::test]
async fn a_key_without_its_passphrase_says_so() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, keyed("keyed"), None).await;
    w.trust(&s, &id).await;
    let asked = attempt();
    w.offer(&s, &id, &asked, KEY_A).await;
    let got = w
        .ask(&s, &id, &asked, "Enter passphrase for key '/k': ")
        .await;
    assert_eq!(got, Err(REFUSED));
    w.ended(&s, &id, &asked, "refused", None).await;
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "needs_you");
    assert_eq!(shown["problem"]["kind"], "passphrase");
    assert_eq!(shown["problem"]["text"], "The key needs a passphrase.");
}

#[tokio::test]
async fn a_host_asks_only_about_its_own_sessions() {
    let mut host = None;
    let mut w = world_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let host = host.unwrap();
    w.rig.add_host("box").await;
    let here = w.agent().await;
    let store = w.rig.store();
    for (id, computer) in [("s-box", "box"), ("s-far", "other")] {
        let mut session = store.get_session(&here).unwrap().unwrap();
        session.id = id.into();
        session.host = computer.into();
        store.upsert_session(&session).unwrap();
    }
    let mine = w.trusted("s-box", "db1").await;
    let theirs = w.trusted("s-far", "db1").await;
    let local = w.trusted(&here, "db1").await;

    let mut yard = Client::connect(&host.run_dir.join("agent.sock")).await;
    let listed = yard
        .call(1, "servers.list", json!({"session_id": "s-box"}))
        .await;
    assert_eq!(listed["result"]["computer"], "box", "{listed}");
    for (session, id) in [("s-far", &theirs), (here.as_str(), &local)] {
        let of = json!({"session_id": session, "id": id, "revision": 1, "attempt": attempt()});
        for (method, params) in [
            ("servers.list", json!({"session_id": session})),
            (
                "servers.secret",
                with(of.clone(), json!({"prompt": PROMPT})),
            ),
            (
                "servers.host_key",
                with(
                    of.clone(),
                    json!({"asked": "h", "key_type": "ssh-ed25519", "key": KEY_A}),
                ),
            ),
            ("servers.result", with(of.clone(), json!({"outcome": "ok"}))),
        ] {
            let answer = yard.call(1, method, params).await;
            assert_eq!(error(&answer).0, error_code::NOT_FOUND, "{method} {answer}");
        }
    }
    let of = json!({"session_id": "s-box", "id": mine});
    for (method, params) in [
        (
            "servers.save",
            json!({"session_id": "s-box", "server": server("x")}),
        ),
        (
            "servers.accept_key",
            with(of.clone(), json!({"fingerprint": PRINT_A})),
        ),
        ("servers.remove", of.clone()),
        ("servers.try", of.clone()),
        ("servers.open", of),
    ] {
        let answer = yard.call(1, method, params).await;
        assert_eq!(error(&answer).0, -32601, "{method} {answer}");
    }
}

#[tokio::test]
async fn the_secret_is_in_no_log_event_or_notice() {
    let mut w = world().await;
    let mut listener = w.listener().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    w.refused_login(&s, &id).await;
    w.result(&s, &id, "failed", Some("some last line")).await;
    let changed = with(server("db1"), json!({"id": id}));
    let saved = w.save(&s, changed, Some(OTHER_PASSWORD)).await;
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(OTHER_PASSWORD.into()));
    w.keychain.broken.store(true, Ordering::SeqCst);
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));
    let params = json!({"session_id": s, "server": server("db2"), "secret": PASSWORD});
    let failed = w.failure("servers.save", params).await;
    let mut told = vec![saved.to_string(), failed.to_string()];
    told.push(w.list(&s).await.to_string());
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_millis(1500), listener.recv_forever()).await
    {
        told.push(line.to_string());
    }
    assert!(told.iter().any(|line| line.contains("server_needs_you")));
    assert!(told.iter().any(|line| line.contains("servers_changed")));
    tracing::info!("the log of the servers works");
    let logged = String::from_utf8_lossy(&log().lock().unwrap()).into_owned();
    assert!(logged.contains("the log of the servers works"));
    told.push(logged);
    for file in ["switchyard.db", "switchyard.db-wal"] {
        let database = std::fs::read(w.rig.cfg.data_dir.join(file)).unwrap();
        told.push(String::from_utf8_lossy(&database).into_owned());
    }
    for text in &told {
        for secret in [PASSWORD, OTHER_PASSWORD] {
            assert!(!text.contains(secret), "a password was shown");
        }
    }
}

#[tokio::test]
async fn what_comes_after_a_login_is_no_refusal() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let login = w.given(&s, &id).await;
    w.ended(&s, &id, &login, "ok", None).await;
    for outcome in [
        "refused",
        "host_key",
        "unreachable",
        "failed",
        "a_word_of_tomorrow",
    ] {
        w.ended(&s, &id, &login, outcome, None).await;
        let shown = w.first(&s).await;
        assert_eq!(shown["state"], "ready", "{outcome}: {shown}");
        assert_eq!(shown.get("problem"), None, "{outcome}");
    }
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn the_answer_says_that_it_was_logged_in() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let login = w.given(&s, &id).await;
    assert!(!w.ended(&s, &id, &login, "ok", None).await);
    assert!(w.ended(&s, &id, &login, "failed", None).await);
    let other = w.given(&s, &id).await;
    assert!(!w.ended(&s, &id, &other, "failed", None).await);
}

const THREE: &str = "Three logins in a row did not finish.";

#[tokio::test]
async fn three_unfinished_logins_hold_the_password_back() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    // Ended without an "ok".
    for _ in 0..3 {
        let login = w.given(&s, &id).await;
        w.ended(&s, &id, &login, "unreachable", None).await;
    }
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "needs_you", "{shown}");
    assert_eq!(shown["problem"]["kind"], "refused");
    assert_eq!(shown["problem"]["text"], THREE);
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));

    // The owner acts, and two that never report are not yet three; an "ok" starts again.
    let changed = with(server("db1"), json!({"id": id}));
    w.save(&s, changed.clone(), Some(PASSWORD)).await;
    w.given(&s, &id).await;
    w.given(&s, &id).await;
    w.rig.cfg.clock_ahead.fetch_add(61, Ordering::SeqCst);
    let third = w.given(&s, &id).await;
    w.ended(&s, &id, &third, "ok", None).await;
    for _ in 0..3 {
        w.given(&s, &id).await;
    }
    // None of them ever said how it ended.
    w.rig.cfg.clock_ahead.fetch_add(61, Ordering::SeqCst);
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));
    assert_eq!(w.first(&s).await["problem"]["text"], THREE);
    w.save(&s, changed, Some(PASSWORD)).await;
    w.trust(&s, &id).await;
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn several_at_once_do_not() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let mut running = Vec::new();
    for _ in 0..6 {
        running.push(w.given(&s, &id).await);
    }
    for login in &running {
        w.ended(&s, &id, login, "ok", None).await;
    }
    w.rig.cfg.clock_ahead.fetch_add(61, Ordering::SeqCst);
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn a_new_name_ends_no_attempt() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let open = attempt();
    w.offer(&s, &id, &open, KEY_A).await;
    w.save(&s, with(server("db9"), json!({"id": id})), None)
        .await;
    assert_eq!(w.ask(&s, &id, &open, PROMPT).await, Ok(PASSWORD.into()));
}

// ---- a slow or hung key store ----

fn leftovers(w: &World) -> Vec<String> {
    w.rig.store().secret_leftovers().unwrap()
}

/// The key store entry each row names, with the address of the row.
fn entries_named(w: &World, s: &str) -> Vec<(String, String)> {
    let rows = w.rig.store().servers_of(s).unwrap();
    rows.iter()
        .filter_map(|row| {
            let data: Value = serde_json::from_str(&row.data).unwrap();
            let entry = data["entry"].as_str()?.to_string();
            Some((entry, data["server"]["address"].as_str()?.to_string()))
        })
        .collect()
}

/// No entry of the key store is without a row or a note, and what a row can be read with is
/// the password that was typed for its address.
fn accounted(w: &World, s: &str, typed_for: &[(&str, &str)]) {
    let rows = entries_named(w, s);
    let notes = leftovers(w);
    for (account, value) in w.keychain.server_entries() {
        let row = rows.iter().find(|(entry, _)| *entry == account);
        assert!(
            row.is_some() || notes.contains(&account),
            "{account} has no row and no note"
        );
        if let Some((_, address)) = row {
            assert!(
                typed_for.contains(&(address.as_str(), value.as_str())),
                "the password under {address} was typed for another address"
            );
        }
    }
}

fn values(w: &World) -> Vec<String> {
    let entries = w.keychain.server_entries();
    entries.into_iter().map(|(_, value)| value).collect()
}

async fn after_the_late_write() {
    tokio::time::sleep(Duration::from_millis(1800)).await;
}

#[tokio::test]
async fn a_write_that_times_out_changes_nothing() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let before = w.first(&s).await;
    w.keychain.slow_set.store(1600, Ordering::SeqCst);
    let moved = with(server("db1"), json!({"id": id, "address": "elsewhere"}));
    let params = json!({"session_id": s, "server": moved, "secret": OTHER_PASSWORD});
    let refused = w.failure("servers.save", params).await;
    assert_eq!(refused["code"], REFUSED, "{refused}");
    assert_eq!(w.first(&s).await, before);
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
    assert_eq!(leftovers(&w).len(), 1, "the entry that is being written");
    assert_ne!(leftovers(&w)[0], entries_named(&w, &s)[0].0);
    after_the_late_write().await;
    assert_eq!(values(&w), [PASSWORD], "the late write is deleted");
    assert_eq!(leftovers(&w), Vec::<String>::new());
}

#[tokio::test]
async fn a_first_save_that_times_out_leaves_the_second() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), None).await;
    w.keychain.slow_set.store(1600, Ordering::SeqCst);
    let same = with(server("db1"), json!({"id": id}));
    let params = json!({"session_id": s, "server": same, "secret": PASSWORD});
    w.failure("servers.save", params).await;
    w.keychain.slow_set.store(0, Ordering::SeqCst);
    w.save(&s, same, Some(OTHER_PASSWORD)).await;
    after_the_late_write().await;
    assert_eq!(values(&w), [OTHER_PASSWORD]);
    assert_eq!(w.first(&s).await["has_secret"], true);
    accounted(&w, &s, &[("db1.internal", OTHER_PASSWORD)]);
}

#[tokio::test]
async fn a_removal_while_a_write_runs_leaves_nothing() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    w.keychain.slow_set.store(1600, Ordering::SeqCst);
    let same = with(server("db1"), json!({"id": id}));
    let params = json!({"session_id": s, "server": same, "secret": OTHER_PASSWORD});
    w.failure("servers.save", params).await;
    let params = json!({"session_id": s, "id": id});
    w.rig.ok("servers.remove", params).await;
    assert_eq!(leftovers(&w).len(), 1, "it stays noted until written");
    after_the_late_write().await;
    assert_eq!(w.keychain.server_entries(), []);
    assert_eq!(leftovers(&w), Vec::<String>::new());
}

#[tokio::test]
async fn no_step_of_a_save_leaves_an_entry_unaccounted() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    let typed = [("db1.internal", PASSWORD), ("elsewhere", OTHER_PASSWORD)];
    let moved = with(server("db1"), json!({"id": id, "address": "elsewhere"}));
    let params = json!({"session_id": s, "server": moved, "secret": OTHER_PASSWORD});

    // Stops before the write: nothing was stored.
    w.keychain.broken.store(true, Ordering::SeqCst);
    w.failure("servers.save", params.clone()).await;
    w.keychain.broken.store(false, Ordering::SeqCst);
    accounted(&w, &s, &typed);

    // Stops after the write and before the row.
    w.keychain.stuck_after_set.store(1600, Ordering::SeqCst);
    w.failure("servers.save", params.clone()).await;
    assert_eq!(values(&w).len(), 2);
    accounted(&w, &s, &typed);
    w.keychain.stuck_after_set.store(0, Ordering::SeqCst);
    after_the_late_write().await;
    accounted(&w, &s, &typed);

    // Stops after the row and before the old entry is gone.
    let noted = leftovers(&w).len();
    w.keychain.keeps.store(true, Ordering::SeqCst);
    w.save(&s, moved, Some(OTHER_PASSWORD)).await;
    assert_eq!(values(&w).len(), 2);
    assert_eq!(leftovers(&w).len(), noted + 1);
    accounted(&w, &s, &typed);
}

#[tokio::test]
async fn an_edit_that_keeps_the_password_keeps_its_entry() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    let first = entries_named(&w, &s)[0].0.clone();
    let changed = with(server("db9"), json!({"id": id, "port": 2222}));
    w.save(&s, changed.clone(), None).await;
    assert_eq!(entries_named(&w, &s)[0].0, first);
    w.save(&s, changed.clone(), Some(OTHER_PASSWORD)).await;
    assert_ne!(entries_named(&w, &s)[0].0, first);
    assert_eq!(values(&w), [OTHER_PASSWORD]);
    let params = json!({"session_id": s, "server": changed, "forget_secret": true});
    w.rig.ok("servers.save", params).await;
    assert_eq!(entries_named(&w, &s), []);
    assert_eq!(values(&w), Vec::<String>::new());
    assert_eq!(leftovers(&w), Vec::<String>::new());
}

#[tokio::test]
async fn remove_waits_for_no_save_and_save_for_no_other_server() {
    let mut w = world().await;
    let s = w.agent().await;
    let stuck = w.add(&s, server("stuck"), Some(PASSWORD)).await;
    let other = w.add(&s, server("other"), None).await;
    w.keychain.slow_set.store(600, Ordering::SeqCst);
    let mut second = w.other_client().await;
    let same = with(server("stuck"), json!({"id": stuck}));
    let params = json!({"session_id": s, "server": same, "secret": OTHER_PASSWORD});
    let saving = tokio::spawn(async move { second.call(1, "servers.save", params).await });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let before = std::time::Instant::now();
    let changed = with(server("other"), json!({"id": other, "port": 2222}));
    w.save(&s, changed, None).await;
    let params = json!({"session_id": s, "id": stuck});
    w.rig.ok("servers.remove", params).await;
    assert!(
        before.elapsed() < Duration::from_millis(400),
        "{:?}",
        before.elapsed()
    );

    // The save that was under way finds its server gone and leaves nothing.
    let answer = saving.await.unwrap();
    assert_eq!(error(&answer).0, error_code::NOT_FOUND, "{answer}");
    assert_eq!(w.keychain.server_entries(), []);
    assert_eq!(names(&w.list(&s).await), ["other"]);
}

#[tokio::test]
async fn a_secret_that_is_being_read_is_not_given_after_a_change_or_a_removal() {
    let mut w = world().await;
    let s = w.agent().await;
    for change in ["save", "remove"] {
        let id = w.trusted(&s, change).await;
        let attempt = attempt();
        w.offer(&s, &id, &attempt, KEY_A).await;
        let revision = w.revision(&s, &id).await;
        w.keychain.slow_get.store(500, Ordering::SeqCst);
        let mut second = w.other_client().await;
        let params = json!({"session_id": s, "id": id, "revision": revision,
            "attempt": attempt, "prompt": PROMPT});
        let asking = tokio::spawn(async move { second.call(1, "servers.secret", params).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let before = std::time::Instant::now();
        if change == "save" {
            let same = with(server(change), json!({"id": id}));
            w.save(&s, same, Some(OTHER_PASSWORD)).await;
        } else {
            let params = json!({"session_id": s, "id": id});
            w.rig.ok("servers.remove", params).await;
        }
        assert!(
            before.elapsed() < Duration::from_millis(400),
            "{change} waited"
        );
        let answer = asking.await.unwrap();
        assert!(answer.get("error").is_some(), "{change}: {answer}");
        w.keychain.slow_get.store(0, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn only_so_many_reads_of_one_server_wait_for_the_key_store() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let mut attempts = Vec::new();
    for _ in 0..12 {
        let attempt = attempt();
        w.offer(&s, &id, &attempt, KEY_A).await;
        attempts.push(attempt);
    }
    let revision = w.revision(&s, &id).await;
    w.keychain.slow_get.store(400, Ordering::SeqCst);
    let mut asking = Vec::new();
    for attempt in attempts {
        let mut client = w.other_client().await;
        let params = json!({"session_id": s, "id": id, "revision": revision,
            "attempt": attempt, "prompt": PROMPT});
        asking.push(tokio::spawn(async move {
            client.call(1, "servers.secret", params).await
        }));
    }
    let mut given = 0;
    for answer in asking {
        given += usize::from(answer.await.unwrap().get("result").is_some());
    }
    assert_eq!(given, 8);
}

// ---- attempts and revisions ----

#[tokio::test]
async fn a_connection_to_what_the_server_was_before_gets_and_says_nothing() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let listed = w.revision(&s, &id).await;
    // The owner changes the address between the list and the key.
    let moved = with(server("db1"), json!({"id": id, "address": "elsewhere"}));
    w.save(&s, moved, None).await;
    let old = json!({"session_id": s, "id": id, "revision": listed, "attempt": attempt()});
    for (method, extra) in [
        (
            "servers.host_key",
            json!({"asked": "h", "key_type": "ssh-ed25519", "key": KEY_A}),
        ),
        ("servers.secret", json!({"prompt": PROMPT})),
        ("servers.result", json!({"outcome": "unreachable"})),
    ] {
        let (code, _) = w.rig.err(method, with(old.clone(), extra)).await;
        assert_eq!(code, REFUSED, "{method}");
    }
    let shown = w.first(&s).await;
    assert_eq!(shown["host_key"], json!({"state": "none"}), "{shown}");
    assert_eq!(shown["state"], "new");
}

#[tokio::test]
async fn many_logins_do_not_push_two_running_connections_out() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    for _ in 0..70 {
        w.worked(&s, &id).await;
    }
    let (first, second) = (attempt(), attempt());
    w.offer(&s, &id, &first, KEY_A).await;
    w.offer(&s, &id, &second, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &first, PROMPT).await, Ok(PASSWORD.into()));
    assert_eq!(w.ask(&s, &id, &second, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn an_ok_is_believed_only_from_a_login_that_could_have_worked() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    w.refused_login(&s, &id).await;
    // No key; the key and no password; a password, and already over.
    let bare = attempt();
    let shown = attempt();
    w.offer(&s, &id, &shown, KEY_A).await;
    for claimed in [bare, shown] {
        assert!(!w.ended(&s, &id, &claimed, "ok", None).await);
        assert!(!w.ended(&s, &id, &claimed, "ok", None).await);
        assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
        assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));
    }

    // Nor does it start the count of unfinished logins again.
    let other = w.trusted(&s, "db2").await;
    for _ in 0..3 {
        let login = w.given(&s, &other).await;
        w.ended(&s, &other, &login, "failed", None).await;
        w.ended(&s, &other, &login, "ok", None).await;
        w.result(&s, &other, "ok", None).await;
    }
    assert_eq!(w.login(&s, &other, PROMPT).await, Err(REFUSED));
}

#[tokio::test]
async fn a_finished_agents_key_cannot_be_accepted() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), None).await;
    w.offer(&s, &id, &attempt(), KEY_A).await;
    w.set_state(&s, SessionState::Done);
    let params = json!({"session_id": s, "server": server("late"), "secret": PASSWORD});
    let (code, _) = w.rig.err("servers.save", params).await;
    assert_eq!(code, error_code::CONFLICT);
    let params = json!({"session_id": s, "id": id, "fingerprint": PRINT_A});
    let (code, _) = w.rig.err("servers.accept_key", params).await;
    assert_eq!(code, error_code::CONFLICT);
    assert_eq!(w.first(&s).await["host_key"]["state"], "offered");
}

#[tokio::test]
async fn an_answer_without_a_login_is_not_ready() {
    let mut w = world().await;
    let s = w.agent().await;
    let desk = with(server("desk"), json!({"protocol": "rdp"}));
    let id = w.add(&s, desk, Some(PASSWORD)).await;
    w.trust(&s, &id).await;
    // Only the server's certificate shows that it answered.
    w.result(&s, &id, "reached", None).await;
    assert_eq!(w.first(&s).await.get("problem"), None);

    let shown = attempt();
    w.offer(&s, &id, &shown, KEY_A).await;
    assert!(!w.ended(&s, &id, &shown, "reached", None).await);
    let row = w.first(&s).await;
    assert_eq!(row["state"], "new", "{row}");
    assert_eq!(row["problem"]["kind"], "reached");
    assert_eq!(
        row["problem"]["text"],
        "It answers. The password was not tried."
    );
    assert!(row["worked_at"].is_string(), "when it was tried");

    // It ends no refusal, and no count of logins that did not finish.
    for refused in [true, false] {
        let changed = with(server("desk"), json!({"protocol": "rdp", "id": id}));
        w.save(&s, changed, Some(PASSWORD)).await;
        for _ in 0..2 {
            let login = attempt();
            w.offer(&s, &id, &login, KEY_A).await;
            assert!(w.ask(&s, &id, &login, "rdp").await.is_ok());
            let outcome = if refused { "refused" } else { "failed" };
            w.ended(&s, &id, &login, outcome, None).await;
            if refused {
                break;
            }
        }
        let shown = attempt();
        w.offer(&s, &id, &shown, KEY_A).await;
        w.ended(&s, &id, &shown, "reached", None).await;
        if refused {
            assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
            assert_eq!(w.login(&s, &id, "rdp").await, Err(REFUSED));
        } else {
            let third = attempt();
            w.offer(&s, &id, &third, KEY_A).await;
            assert!(w.ask(&s, &id, &third, "rdp").await.is_ok());
            w.ended(&s, &id, &third, "failed", None).await;
            assert_eq!(w.first(&s).await["state"], "needs_you");
        }
    }
}

#[tokio::test]
async fn after_a_refusal_no_older_login_clears_it() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let first = w.given(&s, &id).await;
    let second = w.given(&s, &id).await;
    w.ended(&s, &id, &first, "refused", None).await;
    w.ended(&s, &id, &second, "ok", None).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
    assert_eq!(w.login(&s, &id, PROMPT).await, Err(REFUSED));

    // One that asks for nothing and began before the refusal.
    let desk = w
        .add(&s, with(server("own"), json!({"auth": "own"})), None)
        .await;
    w.trust(&s, &desk).await;
    let early = attempt();
    w.offer(&s, &desk, &early, KEY_A).await;
    w.refused_without_question(&s, &desk).await;
    w.ended(&s, &desk, &early, "ok", None).await;
    let all = w.list(&s).await;
    assert_eq!(named(&all, "own")["problem"]["kind"], "refused");
}

#[tokio::test]
async fn a_refusal_from_a_login_that_is_over_changes_nothing() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let ended = w.given(&s, &id).await;
    w.ended(&s, &id, &ended, "unreachable", None).await;
    w.ended(&s, &id, &ended, "refused", None).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "unreachable");

    // Settled by a login that worked since.
    let settled = w.given(&s, &id).await;
    w.worked(&s, &id).await;
    w.ended(&s, &id, &settled, "refused", None).await;
    assert_eq!(w.first(&s).await["state"], "ready");
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn an_answer_without_a_login_leaves_a_waiting_key() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let early = attempt();
    w.offer(&s, &id, &early, KEY_A).await;
    w.offer(&s, &id, &attempt(), KEY_B).await;
    w.ended(&s, &id, &early, "reached", None).await;
    let row = w.first(&s).await;
    assert_eq!(row["problem"]["kind"], "host_key_changed", "{row}");
    assert_eq!(row["state"], "needs_you");
}

#[tokio::test]
async fn reached_is_neither_a_login_nor_an_unfinished_one() {
    let mut w = world().await;
    let s = w.agent().await;
    let desk = with(server("desk"), json!({"protocol": "rdp"}));
    let id = w.add(&s, desk, Some(PASSWORD)).await;
    w.trust(&s, &id).await;
    let mut last = String::new();
    for _ in 0..4 {
        last = attempt();
        w.offer(&s, &id, &last, KEY_A).await;
        assert!(w.ask(&s, &id, &last, "rdp").await.is_ok());
        assert!(!w.ended(&s, &id, &last, "reached", None).await);
    }
    // Long after, none of them counts as a login that did not finish.
    w.rig.cfg.clock_ahead.fetch_add(120, Ordering::SeqCst);
    let next = attempt();
    w.offer(&s, &id, &next, KEY_A).await;
    assert!(w.ask(&s, &id, &next, "rdp").await.is_ok());
    w.ended(&s, &id, &next, "reached", None).await;
    // The desktop appeared after all.
    w.ended(&s, &id, &last, "ok", None).await;
    assert_eq!(w.first(&s).await["state"], "ready");
}

#[tokio::test]
async fn a_server_that_lets_the_user_in_without_asking_is_said() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let open = attempt();
    w.offer(&s, &id, &open, KEY_A).await;
    assert!(!w.ended(&s, &id, &open, "ok", None).await);
    let row = w.first(&s).await;
    assert_eq!(row["state"], "new", "{row}");
    assert_eq!(row["problem"]["kind"], "reached");
    assert_eq!(
        row["problem"]["text"],
        "It let this user in without asking for the password."
    );
    // The login did happen: how the connection ends says nothing about it.
    assert!(w.ended(&s, &id, &open, "failed", None).await);
    assert_eq!(w.first(&s).await, row);

    // It ends no refusal.
    w.refused_login(&s, &id).await;
    let again = attempt();
    w.offer(&s, &id, &again, KEY_A).await;
    w.ended(&s, &id, &again, "ok", None).await;
    assert_eq!(w.first(&s).await["problem"]["kind"], "refused");
}

#[tokio::test]
async fn a_save_for_an_agent_that_is_removed_meanwhile_leaves_nothing() {
    let mut w = world().await;
    let s = id_of(&w.rig.scratch(json!({})).await);
    w.set_state(&s, SessionState::Failed);
    w.keychain.slow_set.store(600, Ordering::SeqCst);
    let mut second = w.other_client().await;
    let params = json!({"session_id": s, "server": server("late"), "secret": PASSWORD});
    let saving = tokio::spawn(async move { second.call(1, "servers.save", params).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    w.rig.ok("sessions.remove", json!({"ids": [s]})).await;
    let answer = saving.await.unwrap();
    assert_eq!(error(&answer).0, error_code::NOT_FOUND, "{answer}");
    assert_eq!(w.rig.store().servers_of(&s).unwrap().len(), 0);
    assert_eq!(w.keychain.server_entries(), []);
}

#[tokio::test]
async fn a_password_read_too_late_for_its_helper_is_not_a_login() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    for _ in 0..3 {
        let attempt = attempt();
        w.offer(&s, &id, &attempt, KEY_A).await;
        let revision = w.revision(&s, &id).await;
        w.keychain.slow_get.store(400, Ordering::SeqCst);
        let mut helper = w.other_client().await;
        let params = json!({"session_id": s, "id": id, "revision": revision,
            "attempt": attempt, "prompt": PROMPT});
        helper.send(1, "servers.secret", params).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(helper);
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    w.keychain.slow_get.store(0, Ordering::SeqCst);
    w.rig.cfg.clock_ahead.fetch_add(120, Ordering::SeqCst);
    w.given(&s, &id).await;
}

// ---- the list ----

#[tokio::test]
async fn a_server_is_added_changed_renamed_and_removed() {
    let mut w = world().await;
    let s = w.agent().await;
    let empty = w.list(&s).await;
    assert_eq!(names(&empty), Vec::<&str>::new());
    assert_eq!(empty["computer"], "this computer");
    assert_eq!(empty["secret_store"], "Keychain");
    assert_eq!(empty["protocols"], json!(["ssh", "rdp"]));

    let first = w.add(&s, server("db1"), Some(PASSWORD)).await;
    w.add(&s, server("web"), None).await;
    let all = w.list(&s).await;
    assert_eq!(names(&all), ["db1", "web"]);
    let db1 = named(&all, "db1");
    assert_eq!(db1["state"], "new");
    assert_eq!(db1["revision"], 1);
    assert_eq!(db1["host_key"], json!({"state": "none"}));

    let changed = with(server("db1-new"), json!({"id": first, "port": 2222}));
    let all = w.save(&s, changed, None).await;
    assert_eq!(names(&all), ["db1-new", "web"]);
    assert_eq!(named(&all, "db1-new")["port"], 2222);
    assert_eq!(named(&all, "db1-new")["revision"], 2);
    assert_eq!(named(&all, "db1-new")["has_secret"], true);

    for i in 3..=20 {
        w.add(&s, server(&format!("s{i}")), None).await;
    }
    let params = json!({"session_id": s, "server": server("s21")});
    let (code, _) = w.rig.err("servers.save", params).await;
    assert_eq!(code, error_code::CONFLICT);
    // Changing one of twenty is no 21st.
    let again = with(server("db1-new"), json!({"id": first}));
    w.save(&s, again.clone(), None).await;

    let params = json!({"session_id": s, "id": first});
    let all = w.rig.ok("servers.remove", params).await;
    assert_eq!(names(&all)[0], "web");
    assert_eq!(all["servers"].as_array().unwrap().len(), 19);
    assert_eq!(w.keychain.server_entries(), []);
    for method in ["servers.remove", "servers.save"] {
        let params = json!({"session_id": s, "id": first, "server": again});
        let (code, _) = w.rig.err(method, params).await;
        assert_eq!(code, error_code::NOT_FOUND, "{method}");
    }
    let params = json!({"session_id": "no-such"});
    let (code, _) = w.rig.err("servers.list", params).await;
    assert_eq!(code, error_code::NOT_FOUND);
}

#[tokio::test]
async fn two_names_that_differ_in_case_are_one() {
    let mut w = world().await;
    let s = w.agent().await;
    w.add(&s, server("db1"), Some(PASSWORD)).await;
    let params = json!({"session_id": s, "server": server("DB1"), "secret": OTHER_PASSWORD});
    let refused = w.failure("servers.save", params).await;
    assert_eq!(refused["code"], error_code::CONFLICT);
    assert_eq!(refused["data"], json!({"field": "name"}));
    assert_eq!(
        refused["message"],
        "This agent already has a server named db1."
    );
    assert_eq!(w.keychain.server_entries().len(), 1, "nothing was written");
    let other = w.agent().await;
    w.add(&other, server("DB1"), None).await;
}

#[tokio::test]
async fn a_secret_is_stored_replaced_forgotten_and_never_answered_by_the_list() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    let of_server = format!("{s}.{id}.");
    let entry = |w: &World, value: &str| {
        let account = entries_named(w, &s)[0].0.clone();
        assert!(account.starts_with(&of_server), "{account}");
        vec![(account, value.to_string())]
    };
    assert_eq!(w.keychain.server_entries(), entry(&w, PASSWORD));
    let same = with(server("db1"), json!({"id": id}));
    let all = w.save(&s, same.clone(), Some(OTHER_PASSWORD)).await;
    assert_eq!(w.keychain.server_entries(), entry(&w, OTHER_PASSWORD));
    let second = named(&all, "db1")["revision"].as_u64().unwrap();
    assert!(second > 1);
    // Without one, or with an empty one, it stays.
    w.save(&s, same.clone(), Some("")).await;
    let all = w.save(&s, same.clone(), None).await;
    assert_eq!(w.keychain.server_entries(), entry(&w, OTHER_PASSWORD));
    assert_eq!(named(&all, "db1")["has_secret"], true);
    assert!(!all.to_string().contains(OTHER_PASSWORD));

    let params = json!({"session_id": s, "server": same, "forget_secret": true});
    let all = w.rig.ok("servers.save", params).await;
    assert_eq!(named(&all, "db1")["has_secret"], false);
    assert!(named(&all, "db1")["revision"].as_u64().unwrap() > second);
    assert_eq!(w.keychain.server_entries(), []);

    // A key store that fails saves nothing.
    w.keychain.broken.store(true, Ordering::SeqCst);
    let moved = with(same, json!({"address": "elsewhere"}));
    for server in [server("db2"), moved] {
        let params = json!({"session_id": s, "server": server, "secret": PASSWORD});
        let refused = w.failure("servers.save", params).await;
        assert_eq!(refused["code"], REFUSED, "{refused}");
        assert_eq!(refused["data"], json!({"field": "secret"}));
    }
    let all = w.list(&s).await;
    assert_eq!(names(&all), ["db1"]);
    assert_eq!(all["servers"][0]["address"], "db1.internal");
}

#[tokio::test]
async fn changing_auth_drops_the_secret() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    let changed = with(keyed("db1"), json!({"id": id}));
    let all = w.save(&s, changed.clone(), None).await;
    assert_eq!(all["servers"][0]["has_secret"], false);
    assert_eq!(w.keychain.server_entries(), []);
    w.save(&s, changed, Some(OTHER_PASSWORD)).await;
    let own = with(server("db1"), json!({"id": id, "auth": "own"}));
    let all = w.save(&s, own, None).await;
    assert_eq!(all["servers"][0]["has_secret"], false);
    assert_eq!(w.keychain.server_entries(), []);
}

#[tokio::test]
async fn changing_the_address_or_port_forgets_the_key() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    w.worked(&s, &id).await;
    let mut renamed = with(server("db9"), json!({"id": id}));
    let all = w.save(&s, renamed.clone(), None).await;
    let kept = &all["servers"][0];
    assert_eq!(kept["host_key"]["state"], "accepted");
    assert_eq!(kept["state"], "ready");
    assert_eq!(kept["has_secret"], true);
    assert_eq!(kept["revision"], 1);

    for change in [
        json!({"address": "other.internal"}),
        json!({"port": 2200}),
        json!({"protocol": "rdp"}),
    ] {
        renamed = with(renamed, change.clone());
        let all = w.save(&s, renamed.clone(), None).await;
        let now = &all["servers"][0];
        assert_eq!(now["host_key"], json!({"state": "none"}), "{change}");
        assert_eq!(now["state"], "new", "{change}");
        assert_eq!(now.get("worked_at"), None, "{change}");
        w.trust(&s, &id).await;
    }
}

#[tokio::test]
async fn a_finished_agents_list_is_shown_and_cannot_be_changed() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), Some(PASSWORD)).await;
    w.set_state(&s, SessionState::Done);
    let all = w.list(&s).await;
    assert_eq!(names(&all), ["db1"]);
    assert_eq!(all["servers"][0]["has_secret"], false);
    let changed = with(server("db2"), json!({"id": id}));
    for server in [changed, server("db3")] {
        let params = json!({"session_id": s, "server": server, "secret": OTHER_PASSWORD});
        let (code, _) = w.rig.err("servers.save", params).await;
        assert_eq!(code, error_code::CONFLICT);
    }
}

// ---- keys ----

#[tokio::test]
async fn the_fingerprint_is_the_one_ssh_shows() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), None).await;
    w.offer(&s, &id, &attempt(), KEY_A).await;
    let offered = w.first(&s).await["host_key"]["offered"].clone();
    assert_eq!(offered["fingerprint"], PRINT_A);
    assert_eq!(offered["key_type"], "ssh-ed25519");

    let desk = with(server("desk"), json!({"protocol": "rdp"}));
    let desk = w.add(&s, desk, None).await;
    let params = json!({"session_id": s, "id": desk, "revision": 1, "attempt": attempt(),
        "asked": "desk", "key_type": "x509", "key": "YWJj"});
    w.rig.ok("servers.host_key", params).await;
    let all = w.list(&s).await;
    let shown = named(&all, "desk");
    assert_eq!(
        shown["host_key"]["offered"]["fingerprint"],
        "ba:78:16:bf:8f:01:cf:ea:41:41:40:de:5d:ae:22:23:\
         b0:03:61:a3:96:17:7a:9c:b4:10:ff:61:f2:00:15:ad"
    );
    assert_eq!(shown["problem"]["text"], "Check the server's certificate.");
}

#[tokio::test]
async fn the_offered_key_is_shown_and_only_that_one_is_accepted() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, server("db1"), None).await;
    let lines = w.offer(&s, &id, &attempt(), KEY_A).await;
    assert_eq!(lines, json!({"lines": []}));
    let shown = w.first(&s).await;
    assert_eq!(shown["host_key"]["state"], "offered");
    assert_eq!(shown["state"], "needs_you");
    assert_eq!(shown["problem"]["kind"], "host_key_new");
    assert_eq!(shown["problem"]["text"], "Check the server's key.");

    let params = json!({"session_id": s, "id": id, "fingerprint": "SHA256:not-that-one"});
    let (code, message) = w.rig.err("servers.accept_key", params).await;
    assert_eq!(code, error_code::CONFLICT);
    assert_eq!(message, "The server shows another key now.");
    assert_eq!(w.first(&s).await["host_key"]["state"], "offered");

    let all = w.accept(&s, &id, PRINT_A).await;
    let accepted = &all["servers"][0];
    assert_eq!(accepted["host_key"]["state"], "accepted");
    assert_eq!(accepted["host_key"]["accepted"]["fingerprint"], PRINT_A);
    assert_eq!(accepted["host_key"].get("offered"), None);
    assert_eq!(accepted["state"], "new");
    assert_eq!(accepted.get("problem"), None);
    let lines = w.offer(&s, &id, &attempt(), KEY_A).await;
    let line = format!("[db1.internal]:22 ssh-ed25519 {KEY_A}");
    assert_eq!(lines, json!({ "lines": [line] }));
}

#[tokio::test]
async fn a_changed_key_needs_the_owner_and_the_old_one_stays_named() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let lines = w.offer(&s, &id, &attempt(), KEY_B).await;
    let line = format!("[db1.internal]:22 ssh-ed25519 {KEY_A}");
    assert_eq!(lines, json!({ "lines": [line] }), "the accepted key");
    let shown = w.first(&s).await;
    assert_eq!(shown["host_key"]["state"], "changed");
    assert_eq!(shown["host_key"]["accepted"]["fingerprint"], PRINT_A);
    assert_ne!(shown["host_key"]["offered"]["fingerprint"], PRINT_A);
    assert_eq!(shown["state"], "needs_you");
    assert_eq!(shown["problem"]["kind"], "host_key_changed");
    assert_eq!(
        shown["problem"]["text"],
        "The server's key has changed. Nothing is sent to it until you accept the new key."
    );
    // The old key offered again ends it.
    w.offer(&s, &id, &attempt(), KEY_A).await;
    let shown = w.first(&s).await;
    assert_eq!(shown["host_key"]["state"], "accepted");
    assert_eq!(shown["state"], "new");
    assert_eq!(shown.get("problem"), None);
}

// ---- how a login ended ----

#[tokio::test]
async fn unreachable_keeps_nothing_back() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let cases = [
        (None, "Could not reach db1.internal."),
        (
            Some("refused"),
            "Could not reach db1.internal: nothing answers on its SSH port.",
        ),
        (
            Some("timeout"),
            "Could not reach db1.internal: no answer in 10 seconds.",
        ),
        (
            Some("name"),
            "Could not reach db1.internal: the name was not found.",
        ),
    ];
    for (detail, text) in cases {
        w.result(&s, &id, "unreachable", detail).await;
        let shown = w.first(&s).await;
        assert_eq!(shown["state"], "unreachable");
        assert_eq!(shown["problem"]["kind"], "unreachable");
        assert_eq!(shown["problem"]["text"], text);
        assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
    }
    for outcome in ["failed", "a_word_of_tomorrow"] {
        w.result(&s, &id, outcome, Some("text of the server")).await;
        let shown = w.first(&s).await;
        assert_eq!(shown["problem"]["kind"], "failed", "{outcome}");
        assert!(!shown.to_string().contains("text of the server"));
        assert_eq!(w.login(&s, &id, PROMPT).await, Ok(PASSWORD.into()));
    }
}

#[tokio::test]
async fn what_only_the_owner_can_mend_has_its_sentence() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, keyed("keyed"), None).await;
    let cases = [
        (
            "key_file",
            Some("missing"),
            "There is no file ~/.ssh/id_deploy on this computer.",
        ),
        (
            "key_file",
            Some("open"),
            "Others can read ~/.ssh/id_deploy. Run `chmod 600 ~/.ssh/id_deploy`.",
        ),
        (
            "no_program",
            None,
            "There is no `ssh` program on this computer.",
        ),
        (
            "old_program",
            None,
            "The `ssh` on this computer is too old: OpenSSH 8.5 or newer is needed.",
        ),
    ];
    for (outcome, detail, text) in cases {
        w.result(&s, &id, outcome, detail).await;
        let shown = w.first(&s).await;
        assert_eq!(shown["state"], "needs_you", "{outcome}");
        assert_eq!(shown["problem"]["kind"], outcome);
        assert_eq!(shown["problem"]["text"], text);
    }
    // A key that was refused without a question, and a login of the owner's own setup.
    let with_passphrase = w.add(&s, keyed("second"), Some(PASSWORD)).await;
    w.trust(&s, &with_passphrase).await;
    let asked = attempt();
    w.offer(&s, &with_passphrase, &asked, KEY_A).await;
    let prompt = "Enter passphrase for key '/k': ";
    assert!(w.ask(&s, &with_passphrase, &asked, prompt).await.is_ok());
    w.ended(&s, &with_passphrase, &asked, "refused", None).await;
    let own = w
        .add(&s, with(server("own"), json!({"auth": "own"})), None)
        .await;
    w.trust(&s, &own).await;
    w.refused_without_question(&s, &own).await;
    let all = w.list(&s).await;
    assert_eq!(
        named(&all, "second")["problem"]["text"],
        "The server refused the key, or the passphrase is wrong."
    );
    assert_eq!(
        named(&all, "own")["problem"]["text"],
        "The server refused your own SSH login. Check that `ssh db1.internal` works in a \
         terminal on this computer."
    );
}

#[tokio::test]
async fn ok_makes_it_ready_and_clears_the_problem() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    w.result(&s, &id, "unreachable", None).await;
    w.worked(&s, &id).await;
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "ready");
    assert_eq!(shown.get("problem"), None);
    assert!(shown["worked_at"].is_string());
}

#[tokio::test]
async fn a_result_of_an_older_revision_is_ignored() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let old = attempt();
    w.offer(&s, &id, &old, KEY_A).await;
    assert_eq!(w.ask(&s, &id, &old, PROMPT).await, Ok(PASSWORD.into()));
    let changed = with(server("db1"), json!({"id": id}));
    w.save(&s, changed, Some(OTHER_PASSWORD)).await;
    let params = json!({"session_id": s, "id": id, "attempt": old, "revision": 1,
        "outcome": "refused"});
    let (code, _) = w.rig.err("servers.result", params).await;
    assert_eq!(code, REFUSED);
    let shown = w.first(&s).await;
    assert_eq!(shown["state"], "new");
    assert_eq!(shown.get("problem"), None);
    assert_eq!(w.login(&s, &id, PROMPT).await, Ok(OTHER_PASSWORD.into()));
}

#[tokio::test]
async fn the_owner_is_told_once_for_a_server_and_a_reason() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.trusted(&s, "db1").await;
    let mut listener = w.listener().await;
    w.refused_login(&s, &id).await;
    for _ in 0..2 {
        w.result(&s, &id, "refused", None).await;
    }
    let said = notices(&mut listener, "server_needs_you", 1).await;
    assert_eq!(said, ["db1: The server refused the password."]);
    // Another reason is told too.
    for _ in 0..2 {
        w.offer(&s, &id, &attempt(), KEY_B).await;
        w.result(&s, &id, "host_key", None).await;
    }
    let said = notices(&mut listener, "server_needs_you", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("has changed"), "{said:?}");
    // And again after it worked.
    // A login that worked beside the refused one; after the owner's new password.
    let changed = with(server("db1"), json!({"id": id}));
    w.save(&s, changed, Some(PASSWORD)).await;
    w.offer(&s, &id, &attempt(), KEY_A).await;
    w.worked(&s, &id).await;
    w.refused_login(&s, &id).await;
    let said = notices(&mut listener, "server_needs_you", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
}

#[tokio::test]
async fn changes_are_told_at_most_once_a_second() {
    let mut w = world().await;
    let s = w.agent().await;
    let mut listener = w.listener().await;
    for name in ["a", "b", "c", "d"] {
        w.add(&s, server(name), None).await;
    }
    let mut told = 0;
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_millis(1600), listener.recv_forever()).await
    {
        if line.to_string().contains("servers_changed") {
            assert!(line.to_string().contains(&s), "{line}");
            told += 1;
        }
    }
    assert_eq!(told, 2, "at once, and once more for the rest");
}
