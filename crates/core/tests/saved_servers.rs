//! The connections saved in Settings: that nothing of them ends with an agent, that they can be
//! tried without one, and that an agent uses only what it was lent. The key store and `yard` are
//! stand-ins.

mod common;

use common::direct::{error, id_of, rig_on, until, Rig, Services, Yard};
use common::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_core::engine::Engine;
use switchyard_core::peer;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};

const PASSWORD: &str = "saved-password-51d0";
const OTHER_PASSWORD: &str = "saved-password-after-7be2";
const OWN_PASSWORD: &str = "own-password-c03a";
const KEY_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIELajWiqnTmqoJmHWch79Clwd75crDhOHYVz2PbFWZDx";
const KEY_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const CERT: &str = "MIIBshowncertificate";
const HELD: i64 = error_code::CREDENTIALS_UNAVAILABLE;
const UNKNOWN: i64 = error_code::NOT_FOUND;
const CONFLICT: i64 = error_code::CONFLICT;
/// Where a session id goes, during a try.
const BOOK: &str = "saved";

#[derive(Default)]
struct Keychain(
    Mutex<HashMap<(String, String), Secret>>,
    /// Milliseconds the next reads take.
    AtomicU64,
);

impl Keychain {
    /// Every server entry: its name and its value.
    fn entries(&self) -> Vec<(String, String)> {
        let entries = self.0.lock().unwrap();
        let mut all: Vec<(String, String)> = entries
            .iter()
            .filter(|((service, _), _)| service == "switchyard-server")
            .map(|((_, account), value)| (account.clone(), value.expose().to_string()))
            .collect();
        all.sort();
        all
    }

    fn passwords(&self) -> Vec<String> {
        let mut all: Vec<String> = self.entries().into_iter().map(|(_, value)| value).collect();
        all.sort();
        all
    }
}

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        std::thread::sleep(Duration::from_millis(self.1.load(Ordering::SeqCst)));
        let key = (service.to_string(), account.to_string());
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Err(std::io::Error::other("no commands here"))
    }
}

struct World {
    rig: Rig,
    keychain: Arc<Keychain>,
    yards: Vec<Yard>,
}

/// Its `yard` notes every `connect` and stays as long as the file `hold` is there.
async fn world() -> World {
    let keychain = Arc::new(Keychain::default());
    let broker = Broker::new(Arc::new(NoCommands))
        .with_platform(Platform::MacOs)
        .with_keychain(keychain.clone());
    let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
    let services: Services = (Arc::new(broker), Arc::new(http));
    let yard = |c: &mut switchyard_core::config::CoreConfig| {
        let dir = c.home.parent().unwrap().to_path_buf();
        let body = format!(
            "#!/bin/sh\n[ \"$1\" = connect ] || exit 0\n\
             echo \"$* $SWITCHYARD_SESSION_ID\" >> {0}/checks\n\
             while [ -e {0}/hold ]; do sleep 0.05; done\n",
            dir.display()
        );
        c.yard_binary = dir.join("yard");
        std::fs::write(&c.yard_binary, body).unwrap();
        std::fs::set_permissions(&c.yard_binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    World {
        rig: rig_on(yard, Some(services)).await,
        keychain,
        yards: Vec::new(),
    }
}

fn ssh(name: &str) -> Value {
    json!({"name": name, "protocol": "ssh", "address": "db1.internal", "user": "deploy",
        "auth": "password"})
}

fn postgres(name: &str) -> Value {
    json!({"name": name, "protocol": "postgres", "address": "db.internal", "user": "agent_ro",
        "auth": "password", "tls": {"mode": "public"}})
}

fn with(mut value: Value, extra: Value) -> Value {
    let all = value.as_object_mut().unwrap();
    all.extend(extra.as_object().unwrap().clone());
    value
}

fn attempt() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{:032x}", NEXT.fetch_add(1, Ordering::SeqCst))
}

fn names(list: &Value) -> Vec<&str> {
    let servers = list["servers"].as_array().unwrap();
    servers
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect()
}

fn by<'a>(list: &'a Value, field: &str, value: &str) -> &'a Value {
    let servers = list["servers"].as_array().unwrap();
    let found = servers.iter().find(|s| s[field] == value);
    found.unwrap_or_else(|| panic!("no {value}: {list}"))
}

impl World {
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

    fn engine(&self) -> Arc<Engine> {
        self.rig.core.as_ref().unwrap().engine.clone()
    }

    fn lend(&self, session: &str, saved: &[&str]) {
        let saved: Vec<String> = saved.iter().map(|id| id.to_string()).collect();
        self.engine().grant_saved_servers(session, &saved).unwrap();
    }

    async fn book(&mut self) -> Value {
        self.rig.ok("saved_servers.list", Value::Null).await
    }

    async fn saved(&mut self, id: &str) -> Value {
        by(&self.book().await, "id", id).clone()
    }

    async fn list(&mut self, session: &str) -> Value {
        let params = json!({"session_id": session});
        self.rig.ok("servers.list", params).await
    }

    /// Saves in Settings and answers the id.
    async fn save(&mut self, server: Value, secret: Option<&str>) -> String {
        let name = server["name"].as_str().unwrap().to_string();
        let mut params = json!({"server": server});
        if let Some(secret) = secret {
            params["secret"] = json!(secret);
        }
        let list = self.rig.ok("saved_servers.save", params).await;
        id_of(by(&list, "name", &name))
    }

    /// Adds a server of the agent's own and answers its id.
    async fn own(&mut self, session: &str, name: &str) -> String {
        let params = json!({"session_id": session, "server": ssh(name), "secret": OWN_PASSWORD});
        let list = self.rig.ok("servers.save", params).await;
        id_of(by(&list, "name", name))
    }

    /// The code, the sentence and the field of a refusal.
    async fn refused(&mut self, method: &str, params: Value) -> (i64, String, Value) {
        let answer = self.rig.client.call(1, method, params).await;
        let (code, message) = error(&answer);
        (code, message, answer["error"]["data"]["field"].clone())
    }

    /// A call of `yard` for `session`, about a server as it is in Settings now.
    async fn asks(
        &mut self,
        method: &str,
        session: &str,
        id: &str,
        attempt: &str,
        extra: Value,
    ) -> Value {
        let revision = self.saved(id).await["revision"].clone();
        let of = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt});
        self.rig.client.call(1, method, with(of, extra)).await
    }

    async fn offer(&mut self, session: &str, id: &str, attempt: &str, key: &str) -> Value {
        let key = json!({"asked": "db1.internal", "key_type": "ssh-ed25519", "key": key});
        self.asks("servers.host_key", session, id, attempt, key)
            .await
    }

    async fn secret(&mut self, session: &str, id: &str, attempt: &str) -> Result<String, i64> {
        let prompt = json!({"prompt": "deploy@db1.internal's password: "});
        let answer = self
            .asks("servers.secret", session, id, attempt, prompt)
            .await;
        match answer.get("error") {
            Some(_) => Err(error(&answer).0),
            None => Ok(answer["result"]["secret"].as_str().unwrap().to_string()),
        }
    }

    /// A connection as `yard` makes it: the key, then the question.
    async fn login(&mut self, session: &str, id: &str) -> Result<String, i64> {
        let attempt = attempt();
        self.offer(session, id, &attempt, KEY_A).await;
        self.secret(session, id, &attempt).await
    }

    async fn accept(&mut self, id: &str) {
        let print = self.saved(id).await["host_key"]["offered"]["fingerprint"].clone();
        let params = json!({"id": id, "fingerprint": print});
        self.rig.ok("saved_servers.accept_key", params).await;
    }

    fn checks(&self) -> Vec<String> {
        let noted = std::fs::read_to_string(self.rig.root.join("checks")).unwrap_or_default();
        noted.lines().map(str::to_string).collect()
    }

    /// Sends `saved_servers.try`, and gives it once the check runs. It runs until `let_go`.
    async fn trying(&self, id: &str) -> Client {
        let before = self.checks().len();
        std::fs::write(self.rig.root.join("hold"), "").unwrap();
        let mut client = Client::connect(&self.rig.cfg.socket_path).await;
        client.send(5, "saved_servers.try", json!({"id": id})).await;
        until("the check runs", || self.checks().len() > before).await;
        client
    }

    async fn let_go(&self, mut client: Client) -> Value {
        std::fs::remove_file(self.rig.root.join("hold")).unwrap();
        let answer = client.recv().await.unwrap();
        assert!(answer.get("error").is_none(), "{answer}");
        answer["result"].clone()
    }

    /// A saved SSH server with a password whose key A the owner accepted in a try.
    async fn trusted(&mut self, name: &str) -> String {
        let id = self.save(ssh(name), Some(PASSWORD)).await;
        let client = self.trying(&id).await;
        self.offer(BOOK, &id, &attempt(), KEY_A).await;
        self.let_go(client).await;
        self.accept(&id).await;
        id
    }

    async fn end(&mut self, session: &str) {
        let keep = json!({"open_draft_pr": false, "comment_back": false,
            "remove_worktree": false, "export_to_obsidian": false});
        let params = json!({"id": session, "steps": keep});
        self.rig.ok("sessions.finish", params).await;
        self.rig
            .wait_for(session, "finished", |s| s["state"] == "done")
            .await;
    }

    fn set_state(&self, id: &str, state: &str) {
        let store = self.rig.store();
        let mut session = store.get_session(id).unwrap().unwrap();
        session.state = serde_json::from_value(json!(state)).unwrap();
        store.upsert_session(&session).unwrap();
    }

    /// What a process below an agent's run gets for one call.
    async fn asked_by_an_agent(&self, method: &str, params: Value) -> Value {
        const SEND: &str = r#"
            my $s = IO::Socket::UNIX->new(Peer => $ARGV[0]) or die "no socket: $!";
            $s->print("$ARGV[1]\n"); $s->flush; print scalar <$s>;"#;
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut perl = std::process::Command::new("perl");
        perl.args(["-MIO::Socket::UNIX", "-e", SEND])
            .arg(&self.rig.cfg.socket_path)
            .arg(request.to_string());
        let out = tokio::task::spawn_blocking(move || perl.output().unwrap())
            .await
            .unwrap();
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
    }
}

// ----- nothing of the book ends with an agent -----

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_password_is_still_there_after_its_save() {
    let mut w = world().await;
    let id = w.save(ssh("db1"), Some(PASSWORD)).await;
    let entries = w.keychain.entries();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].0.starts_with(&format!("saved.{id}.")));
    assert_eq!(entries[0].1, PASSWORD);

    // A new name keeps it, a new password takes its place, and only "forget" deletes it.
    w.save(with(ssh("db2"), json!({"id": id})), None).await;
    assert_eq!(w.keychain.passwords(), [PASSWORD]);
    w.save(with(ssh("db2"), json!({"id": id})), Some(OTHER_PASSWORD))
        .await;
    assert_eq!(w.keychain.passwords(), [OTHER_PASSWORD]);
    assert_eq!(w.saved(&id).await["has_secret"], true);
    let forget = json!({"server": with(ssh("db2"), json!({"id": id})), "forget_secret": true});
    w.rig.ok("saved_servers.save", forget).await;
    assert!(w.keychain.entries().is_empty());
    assert!(w.rig.store().saved_secret_leftovers().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_agent_leaves_the_saved_password() {
    let mut w = world().await;
    let saved = w.trusted("db1").await;
    let session = w.agent().await;
    w.own(&session, "own").await;
    w.lend(&session, &[&saved]);
    let before = w.saved(&saved).await;
    assert_eq!(w.keychain.passwords(), [OWN_PASSWORD, PASSWORD]);

    w.end(&session).await;
    let keychain = w.keychain.clone();
    until("the agent's own password is deleted", || {
        keychain.passwords() == [PASSWORD]
    })
    .await;
    assert_eq!(w.saved(&saved).await, before);
    assert_eq!(names(&w.list(&session).await), ["own"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_agent_leaves_the_saved_row() {
    let mut w = world().await;
    let saved = w.trusted("db1").await;
    let session = id_of(&w.rig.scratch(json!({"first_prompt": "x"})).await);
    w.own(&session, "own").await;
    w.lend(&session, &[&saved]);
    let before = w.saved(&saved).await;
    w.set_state(&session, "failed");
    w.rig.ok("sessions.remove", json!({"ids": [session]})).await;
    assert_eq!(w.saved(&saved).await, before);
    assert_eq!(w.keychain.passwords(), [PASSWORD]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_goes_with_its_session() {
    let mut w = world().await;
    let saved = w.trusted("db1").await;
    let mut sessions = Vec::new();
    for _ in 0..4 {
        let session = id_of(&w.rig.scratch(json!({"first_prompt": "x"})).await);
        w.lend(&session, &[&saved]);
        sessions.push(session);
    }
    let [finished, removed, swept, stays] = [0, 1, 2, 3].map(|n: usize| sessions[n].clone());
    w.end(&finished).await;
    w.set_state(&removed, "failed");
    w.rig.ok("sessions.remove", json!({"ids": [removed]})).await;
    let store = w.rig.store();
    let mut left = vec![swept.clone(), stays.clone()];
    left.sort();
    until("the grants of both are gone", || {
        store.sessions_with_grants().unwrap() == left
    })
    .await;

    // As after a stop between the end of an agent and what follows it.
    w.rig.stop_core().await;
    w.rig
        .store()
        .delete_session_at(&swept, chrono::Utc::now())
        .unwrap();
    w.rig.start_core().await;
    until("the grant of the session that is gone is swept", || {
        store.sessions_with_grants().unwrap() == [stays.clone()]
    })
    .await;
    assert_eq!(names(&w.list(&stays).await), ["db1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_of_core_sweeps_no_saved_connection() {
    let mut w = world().await;
    let saved = w.trusted("db1").await;
    let before = w.saved(&saved).await;
    // An agent that is gone, for which the start has something to delete.
    let gone = id_of(&w.rig.scratch(json!({"first_prompt": "x"})).await);
    w.own(&gone, "own").await;
    w.rig.stop_core().await;
    w.rig
        .store()
        .delete_session_at(&gone, chrono::Utc::now())
        .unwrap();
    w.rig.start_core().await;
    let keychain = w.keychain.clone();
    until("the start has swept", || keychain.passwords() == [PASSWORD]).await;
    assert_eq!(w.saved(&saved).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_noted_saved_entry_that_a_row_names_survives_a_start() {
    let mut w = world().await;
    w.save(ssh("db1"), Some(PASSWORD)).await;
    // As a stop between the row and its note leaves it, and one that a stop left over.
    let entry = w.keychain.entries()[0].0.clone();
    let service = "switchyard-server";
    let late = "saved.0-0.late";
    w.keychain
        .set(service, late, &Secret::new(OTHER_PASSWORD.into()))
        .unwrap();
    w.rig.stop_core().await;
    let store = w.rig.store();
    for account in [entry.as_str(), late] {
        store.note_secret_leftover(account).unwrap();
    }
    w.rig.start_core().await;
    until("the notes are worked off", || {
        store.saved_secret_leftovers().unwrap().is_empty()
    })
    .await;
    assert_eq!(w.keychain.entries(), [(entry, PASSWORD.to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_connection_takes_its_password_along() {
    let mut w = world().await;
    let jump = w.save(ssh("jump"), Some(PASSWORD)).await;
    let behind = with(postgres("orders"), json!({"through": jump}));
    let database = w.save(behind, Some(OTHER_PASSWORD)).await;
    let session = id_of(&w.rig.scratch(json!({"first_prompt": "x"})).await);
    w.lend(&session, &[&jump, &database]);

    let (code, message, _) = w.refused("saved_servers.remove", json!({"id": jump})).await;
    assert_eq!(code, CONFLICT);
    assert!(message.starts_with("orders goes through"), "{message}");
    assert_eq!(w.keychain.entries().len(), 2);

    let list = w
        .rig
        .ok("saved_servers.remove", json!({"id": database}))
        .await;
    assert_eq!(names(&list), ["jump"]);
    assert_eq!(w.keychain.passwords(), [PASSWORD]);
    assert_eq!(names(&w.list(&session).await), ["jump"]);
    assert!(w.rig.store().saved_secret_leftovers().unwrap().is_empty());
}

// ----- the book itself -----

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_connection_can_be_tried_without_an_agent() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let mut listener = Client::connect(&w.rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    let client = w.trying(&id).await;
    assert_eq!(w.checks().last().unwrap(), "connect db1 --check saved");
    let (code, message, _) = w.refused("saved_servers.try", json!({"id": id})).await;
    assert_eq!(code, CONFLICT, "{message}");
    let list = w.list(BOOK).await;
    assert_eq!((names(&list), &list["usable"]), (vec!["db1"], &json!(true)));
    let login = attempt();
    w.offer(BOOK, &id, &login, KEY_A).await;
    assert_eq!(w.secret(BOOK, &id, &login).await, Ok(PASSWORD.into()));
    w.asks(
        "servers.result",
        BOOK,
        &id,
        &login,
        json!({"outcome": "ok"}),
    )
    .await;
    let list = w.let_go(client).await;
    assert_eq!(by(&list, "id", &id)["state"], "ready", "{list}");
    loop {
        let event = listener.recv().await.unwrap();
        assert_ne!(event["params"]["type"], "notice", "{event}");
        if event["params"]["type"] == "saved_servers_changed" {
            break;
        }
    }

    // One that says nothing is shown as failed, as for an agent's.
    let list = w.rig.ok("saved_servers.try", json!({"id": id})).await;
    assert_eq!(by(&list, "id", &id)["problem"]["kind"], "failed", "{list}");
}

#[tokio::test(flavor = "multi_thread")]
async fn its_password_goes_out_only_during_a_try() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let jump = w.trusted("jump").await;
    assert_eq!(w.login(BOOK, &id).await, Err(UNKNOWN));

    // Another connection's try says nothing of this one.
    let client = w.trying(&jump).await;
    assert_eq!(w.login(BOOK, &id).await, Err(UNKNOWN));
    assert_eq!(names(&w.list(BOOK).await), ["jump"]);
    w.let_go(client).await;

    // That of a database also of the server on its way.
    let behind = with(postgres("orders"), json!({"through": jump}));
    let database = w.save(behind, Some(OTHER_PASSWORD)).await;
    let client = w.trying(&database).await;
    assert_eq!(names(&w.list(BOOK).await), ["jump", "orders"]);
    assert_eq!(w.login(BOOK, &jump).await, Ok(PASSWORD.into()));
    assert_eq!(w.login(BOOK, &id).await, Err(UNKNOWN));

    // An agent that asks in that moment gets nothing.
    let session = w.agent().await;
    let answer = w
        .asked_by_an_agent("servers.list", json!({"session_id": BOOK}))
        .await;
    assert_eq!(answer["error"]["code"], UNKNOWN, "{answer}");
    let late = attempt();
    w.offer(BOOK, &jump, &late, KEY_A).await;
    let params = json!({"session_id": BOOK, "id": jump, "attempt": late, "prompt": "password:",
        "revision": w.saved(&jump).await["revision"]});
    let answer = w.asked_by_an_agent("servers.secret", params).await;
    assert_eq!(answer["error"]["code"], UNKNOWN, "{answer}");
    assert_eq!(w.login(&session, &jump).await, Err(UNKNOWN));

    // An attempt of the try is worth nothing after it.
    w.let_go(client).await;
    assert_eq!(w.secret(BOOK, &jump, &late).await, Err(UNKNOWN));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_read_from_or_written_to_the_book_outside_a_try() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let before = w.saved(&id).await;
    let params = json!({"session_id": BOOK});
    assert_eq!(w.refused("servers.list", params).await.0, UNKNOWN);
    let answer = w.offer(BOOK, &id, &attempt(), KEY_B).await;
    assert_eq!(error(&answer).0, UNKNOWN);
    let refused = json!({"outcome": "refused"});
    let answer = w
        .asks("servers.result", BOOK, &id, &attempt(), refused)
        .await;
    assert_eq!(error(&answer).0, UNKNOWN);
    assert_eq!(w.saved(&id).await, before);

    // Nor do the methods of an agent's list ever take the book for one, a try or not.
    let client = w.trying(&id).await;
    let of = json!({"session_id": BOOK, "id": id});
    let save = json!({"session_id": BOOK, "server": with(ssh("x"), json!({"id": id}))});
    let accept = with(of.clone(), json!({"fingerprint": "SHA256:x"}));
    for (method, params) in [
        ("servers.save", save),
        ("servers.remove", of.clone()),
        ("servers.accept_key", accept),
        ("servers.try", of.clone()),
        ("servers.open", of),
    ] {
        assert_eq!(w.refused(method, params).await.0, UNKNOWN, "{method}");
    }
    w.let_go(client).await;
    assert_eq!(w.saved(&id).await["name"], "db1");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_cannot_list_try_or_change_the_book() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    w.agent().await;
    let before = w.book().await;
    let of = json!({"id": id});
    for (method, params) in [
        ("saved_servers.list", json!({})),
        ("saved_servers.try", of.clone()),
        ("saved_servers.remove", of.clone()),
        ("saved_servers.save", json!({"server": ssh("mine")})),
        (
            "saved_servers.accept_key",
            with(of, json!({"fingerprint": "SHA256:x"})),
        ),
    ] {
        let answer = w.asked_by_an_agent(method, params.clone()).await;
        assert_eq!(
            answer["error"]["code"],
            error_code::CALLER_REFUSED,
            "{method}: {answer}"
        );
        // Nor a process that cannot be told from one.
        let call = Call::parse(method, &params).unwrap();
        let engine = w.engine();
        let refused = peer::serve(None, engine.call(&Scope::Local, call)).await;
        let code = refused.unwrap_err().code;
        assert_eq!(code, error_code::CALLER_REFUSED, "{method}");
    }
    assert_eq!(w.book().await, before);
    assert_eq!(w.checks().len(), 1, "only the try of the owner");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_book_keeps_the_rules_of_an_agents_servers() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let list = w.book().await;
    assert_eq!(list["protocols"], json!(["ssh"]));
    assert_eq!(list["database_protocols"], json!(["postgres", "mongodb"]));

    let desktop = with(ssh("win"), json!({"protocol": "rdp"}));
    let option = with(ssh("x"), json!({"address": "-oProxyCommand=x"}));
    let nowhere = with(postgres("orders"), json!({"through": "nobody"}));
    for (server, code, field) in [
        (desktop, error_code::INVALID_PARAMS, "protocol"),
        (option, error_code::INVALID_PARAMS, "address"),
        (nowhere, error_code::INVALID_PARAMS, "through"),
        (ssh("DB1"), CONFLICT, "name"),
    ] {
        let (found, message, at) = w
            .refused("saved_servers.save", json!({"server": server}))
            .await;
        assert_eq!((found, at), (code, json!(field)), "{message}");
        if code == CONFLICT {
            assert_eq!(message, "There is already a saved connection named db1.");
        }
    }

    // Another key than the accepted one: nothing goes out until the owner accepts it.
    let client = w.trying(&id).await;
    let other = attempt();
    w.offer(BOOK, &id, &other, KEY_B).await;
    assert_eq!(w.secret(BOOK, &id, &other).await, Err(HELD));
    let list = w.let_go(client).await;
    let changed = by(&list, "id", &id);
    assert_eq!(changed["problem"]["kind"], "host_key_changed", "{list}");

    // A refused login is held back until the next try.
    let client = w.trying(&id).await;
    let login = attempt();
    w.offer(BOOK, &id, &login, KEY_A).await;
    assert_eq!(w.secret(BOOK, &id, &login).await, Ok(PASSWORD.into()));
    let refused = json!({"outcome": "refused"});
    w.asks("servers.result", BOOK, &id, &login, refused).await;
    assert_eq!(w.login(BOOK, &id).await, Err(HELD));
    let list = w.let_go(client).await;
    assert_eq!(by(&list, "id", &id)["problem"]["kind"], "refused", "{list}");
    let client = w.trying(&id).await;
    assert_eq!(w.login(BOOK, &id).await, Ok(PASSWORD.into()));
    w.let_go(client).await;
}

// ----- lent to an agent -----

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_uses_only_what_was_granted() {
    let mut w = world().await;
    let lent = w.trusted("lent").await;
    let kept = w.trusted("kept").await;
    let session = w.agent().await;
    let other = w.agent().await;
    w.own(&session, "own").await;
    w.lend(&session, &[&lent]);

    let list = w.list(&session).await;
    assert_eq!(names(&list), ["own", "lent"]);
    let marks = |name| by(&list, "name", name)["saved"].clone();
    assert_eq!((marks("lent"), marks("own")), (json!(true), Value::Null));
    assert_eq!(w.login(&session, &lent).await, Ok(PASSWORD.into()));

    for (session, id) in [(&session, &kept), (&other, &lent)] {
        let before = w.saved(id).await;
        assert_eq!(w.login(session, id).await, Err(UNKNOWN));
        let answer = w.offer(session, id, &attempt(), KEY_B).await;
        assert_eq!(error(&answer).0, UNKNOWN);
        let answer = w
            .asks(
                "servers.result",
                session,
                id,
                &attempt(),
                json!({"outcome": "refused"}),
            )
            .await;
        assert_eq!(error(&answer).0, UNKNOWN);
        assert_eq!(w.saved(id).await, before);
    }
    assert!(names(&w.list(&other).await).is_empty());

    // Taken back in the middle of a login: what was shown before counts for nothing.
    let late = attempt();
    w.offer(&session, &lent, &late, KEY_A).await;
    w.engine().end_saved_grants(&session).unwrap();
    assert_eq!(w.secret(&session, &lent, &late).await, Err(UNKNOWN));
    assert_eq!(names(&w.list(&session).await), ["own"]);
    assert_eq!(w.saved(&lent).await["has_secret"], true);
}

/// The key store took its time, and the next run has ended this one's access meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_password_that_was_being_read_does_not_go_out_after_its_grant() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let session = w.agent().await;
    w.lend(&session, &[&id]);
    let login = attempt();
    w.offer(&session, &id, &login, KEY_A).await;
    w.keychain.1.store(500, Ordering::SeqCst);
    let engine = w.engine();
    let (given, _) = tokio::join!(w.secret(&session, &id, &login), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        engine.end_saved_grants(&session).unwrap();
    });
    assert_eq!(given, Err(UNKNOWN));
}

/// Not a test: a program that leaves the process that started it, sends the line in `LEFT_ASKS`
/// to Core and writes the answer. macOS hides the environment of its own programs, not of this.
#[test]
#[ignore = "started by the test of a detached agent"]
fn left_and_asks() {
    use std::io::{BufRead, BufReader, Write};
    let Ok(line) = std::env::var("LEFT_ASKS") else {
        return;
    };
    let parent = std::env::var("LEFT_PARENT").unwrap();
    // SAFETY: a plain system call.
    unsafe { libc::setsid() };
    while std::os::unix::process::parent_id().to_string() == parent {
        std::thread::sleep(Duration::from_millis(10));
    }
    let socket = std::env::var("SWITCHYARD_SOCKET").unwrap();
    let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    writeln!(stream, "{line}").unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    std::fs::write(std::env::var("LEFT_ANSWER").unwrap(), answer).unwrap();
}

/// What a program gets that an agent of `session` started and that has left its run.
async fn asked_by_one_that_left(w: &World, session: &str, method: &str, params: &Value) -> Value {
    let file = w.rig.root.join(format!("left-{}", attempt()));
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            r#"LEFT_PARENT=$$ "$1" --ignored --exact left_and_asks >/dev/null 2>&1 &"#,
            "sh",
        ])
        .arg(std::env::current_exe().unwrap())
        .env("LEFT_ASKS", line.to_string())
        .env("LEFT_ANSWER", &file)
        .env("SWITCHYARD_SESSION_ID", session)
        .env("SWITCHYARD_SOCKET", &w.rig.cfg.socket_path)
        .status()
        .unwrap();
    assert!(status.success());
    let answer = || std::fs::read_to_string(&file).unwrap_or_default();
    until("the answer", || answer().ends_with('\n')).await;
    serde_json::from_str(&answer()).unwrap()
}

/// The run of another agent, in a process of its own: it claims `session` and then sends each
/// line it reads, itself or, after `below `, from a process below it.
struct OtherRun(
    std::process::Child,
    std::io::BufReader<std::process::ChildStdout>,
);

impl OtherRun {
    fn start(w: &World, session: &str) -> OtherRun {
        const RUN: &str = r#"
            sub ask { my $s = IO::Socket::UNIX->new(Peer => $ARGV[0]) or die "no socket: $!";
                $s->print("$_[0]\n"); $s->flush; return ($s, scalar <$s>); }
            $| = 1;
            my ($run, $claimed) = ask($ARGV[1]);
            print $claimed;
            while (my $line = <STDIN>) {
                chomp $line;
                if ($line =~ s/^below //) {
                    my $pid = fork;
                    if (!$pid) { print +(ask($line))[1]; exit 0; }
                    waitpid $pid, 0;
                } else { print +(ask($line))[1]; }
            }"#;
        let claim = json!({"jsonrpc": "2.0", "id": 1, "method": "runs.claim",
            "params": {"session_id": session}});
        let mut child = std::process::Command::new("perl")
            .args(["-MIO::Socket::UNIX", "-e", RUN])
            .arg(&w.rig.cfg.socket_path)
            .arg(claim.to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut run = OtherRun(child, out);
        let claimed = run.answer();
        assert!(claimed.get("error").is_none(), "{claimed}");
        run
    }

    fn answer(&mut self) -> Value {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut self.1, &mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line:?}"))
    }

    fn asks(&mut self, how: &str, method: &str, params: &Value) -> Value {
        let line = json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params});
        std::io::Write::write_all(
            self.0.stdin.as_mut().unwrap(),
            format!("{how}{line}\n").as_bytes(),
        )
        .unwrap();
        self.answer()
    }
}

impl Drop for OtherRun {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_agents_own_run_speaks_for_a_lent_connection() {
    const REFUSED: i64 = error_code::CALLER_REFUSED;
    let mut w = world().await;
    let id = w.trusted("db1").await;
    // Started first: this process holds the run of `session`, and would start it as its agent.
    let other_id = id_of(&w.rig.scratch(json!({})).await);
    let mut other = OtherRun::start(&w, &other_id);
    let session = w.agent().await;
    w.lend(&session, &[&id]);
    let idle = id_of(&w.rig.scratch(json!({})).await);
    w.lend(&idle, &[&id]);
    let before = w.saved(&id).await;
    let of = |session: &str, extra: Value| {
        let of = json!({"session_id": session, "id": id, "revision": before["revision"],
            "attempt": attempt()});
        with(of, extra)
    };
    let key = |key: &str| json!({"asked": "db1.internal", "key_type": "ssh-ed25519", "key": key});
    let outside = std::os::unix::process::parent_id();
    for (method, extra) in [
        ("servers.host_key", key(KEY_B)),
        ("servers.result", json!({"outcome": "unreachable"})),
        ("servers.secret", json!({"prompt": "password:"})),
    ] {
        let params = of(&session, extra.clone());
        for how in ["", "below "] {
            let said = other.asks(how, method, &params);
            assert_eq!(said["error"]["code"], REFUSED, "{method} {how}: {said}");
        }
        // One of no run, one that the system did not name, and one for an agent without a run.
        let idle = of(&idle, extra);
        let core = std::process::id();
        for (pid, params) in [
            (Some(outside), &params),
            (None, &params),
            (Some(core), &idle),
        ] {
            let call = Call::parse(method, params).unwrap();
            let engine = w.engine();
            let refused = peer::serve(pid, engine.call(&Scope::Local, call)).await;
            assert_eq!(refused.unwrap_err().code, REFUSED, "{method} {pid:?}");
        }
        assert_eq!(w.saved(&id).await, before, "{method}");
    }
    // Nor does one become the agent's run by claiming it, which would also give the caller all
    // that the agent is started with. For its own agent it gets the usual answer.
    let claim = |session: &str| json!({"session_id": session, "take_over": true});
    let said = other.asks("below ", "runs.claim", &claim(&session));
    assert_eq!(said["error"]["code"], REFUSED, "{said}");
    let own = json!({"session_id": other_id});
    let said = other.asks("below ", "runs.claim", &own);
    assert_eq!(said["error"]["code"], CONFLICT, "{said}");
    // An app that an agent started still starts the others.
    let third = json!({"session_id": id_of(&w.rig.scratch(json!({})).await)});
    let said = other.asks("below ", "runs.claim", &third);
    assert!(said["result"]["argv"].is_array(), "{said}");

    // What the agent itself starts is heard, also after it has left the run.
    let shown = of(&session, key(KEY_A));
    let said = w.asked_by_an_agent("servers.host_key", shown.clone()).await;
    assert!(said["result"]["lines"].is_array(), "{said}");
    let shown = of(&session, key(KEY_B));
    let said = asked_by_one_that_left(&w, &session, "servers.host_key", &shown).await;
    assert!(said["result"]["lines"].is_array(), "{said}");
    assert_eq!(w.saved(&id).await["host_key"]["state"], "changed");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_cores_own_check_speaks_for_the_book() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let client = w.trying(&id).await;
    let before = w.saved(&id).await;
    let params = json!({"session_id": BOOK, "id": id, "revision": before["revision"],
        "attempt": attempt(), "asked": "db1.internal", "key_type": "ssh-ed25519", "key": KEY_B});
    let call = Call::parse("servers.host_key", &params).unwrap();
    let engine = w.engine();
    let outside = Some(std::os::unix::process::parent_id());
    let refused = peer::serve(outside, engine.call(&Scope::Local, call)).await;
    assert_eq!(refused.unwrap_err().code, UNKNOWN);
    assert_eq!(w.saved(&id).await, before);
    assert_eq!(w.login(BOOK, &id).await, Ok(PASSWORD.into()));
    w.let_go(client).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_connection_is_used_at_once() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let session = w.agent().await;
    w.lend(&session, &[&id]);
    w.list(&session).await;
    let mut listener = Client::connect(&w.rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    let late = attempt();
    w.offer(&session, &id, &late, KEY_A).await;
    let changed = with(ssh("db1"), json!({"id": id, "user": "reader"}));
    w.save(changed, Some(OTHER_PASSWORD)).await;
    // The login that began before belongs to what it was then.
    assert_eq!(w.secret(&session, &id, &late).await, Err(HELD));
    assert_eq!(w.list(&session).await["servers"][0]["user"], "reader");
    assert_eq!(w.login(&session, &id).await, Ok(OTHER_PASSWORD.into()));
    loop {
        let event = listener.recv().await.unwrap();
        let of = &event["params"]["data"]["session_id"];
        if event["params"]["type"] == "servers_changed" && of == session.as_str() {
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_login_is_held_back_in_the_book() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let first = w.agent().await;
    let second = w.agent().await;
    w.lend(&first, &[&id]);
    w.lend(&second, &[&id]);
    let chosen = [id.clone()];
    assert_eq!(w.engine().saved_servers_problem(&chosen).unwrap(), None);

    let login = attempt();
    w.offer(&first, &id, &login, KEY_A).await;
    assert_eq!(w.secret(&first, &id, &login).await, Ok(PASSWORD.into()));
    let refused = json!({"outcome": "refused"});
    w.asks("servers.result", &first, &id, &login, refused).await;
    assert_eq!(w.saved(&id).await["problem"]["kind"], "refused");
    assert_eq!(w.login(&second, &id).await, Err(HELD));
    let problem = w.engine().saved_servers_problem(&chosen).unwrap().unwrap();
    assert_eq!(problem.id, id);
    assert_eq!(problem.text, "db1: The server refused the password.");

    // The owner puts it right in one place.
    let client = w.trying(&id).await;
    w.let_go(client).await;
    assert_eq!(w.login(&second, &id).await, Ok(PASSWORD.into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_cannot_change_a_granted_connection() {
    let mut w = world().await;
    let id = w.trusted("db1").await;
    let session = w.agent().await;
    w.lend(&session, &[&id]);
    let before = w.book().await;
    let of = json!({"session_id": session, "id": id});
    let save = json!({"session_id": session, "server": with(ssh("x"), json!({"id": id})),
        "secret": OTHER_PASSWORD});
    for (method, params) in [
        ("servers.save", save),
        ("servers.remove", of.clone()),
        (
            "servers.accept_key",
            with(of.clone(), json!({"fingerprint": "SHA256:x"})),
        ),
        ("servers.try", of),
    ] {
        let (code, message, _) = w.refused(method, params).await;
        assert_eq!(code, CONFLICT, "{method}: {message}");
        assert_eq!(
            message,
            "This connection is saved in Settings. Change it there."
        );
    }
    assert_eq!(w.book().await, before);
    assert_eq!(w.keychain.passwords(), [PASSWORD]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_needs_the_server_it_goes_through() {
    let mut w = world().await;
    let jump = w.trusted("jump").await;
    let behind = with(postgres("orders"), json!({"through": jump}));
    let database = w.save(behind, Some(OTHER_PASSWORD)).await;
    let session = w.agent().await;
    let engine = w.engine();
    let alone = [database.clone()];
    let refused = engine.grant_saved_servers(&session, &alone).unwrap_err();
    assert_eq!(
        (refused.code, refused.message.as_str()),
        (CONFLICT, "orders goes through jump. Choose jump too.")
    );
    assert!(names(&w.list(&session).await).is_empty());
    let problem = engine.saved_servers_problem(&alone).unwrap().unwrap();
    assert_eq!(
        problem.text,
        "orders goes through jump, which is not chosen."
    );
    // A certificate that an authority vouches for is nothing the owner has to accept.
    let both = [database.clone(), jump.clone()];
    assert_eq!(engine.saved_servers_problem(&both).unwrap(), None);
    w.lend(&session, &[&database, &jump]);
    let list = w.list(&session).await;
    assert_eq!(names(&list), ["jump", "orders"]);
    let trust = json!({"asked": "db.internal:5432", "key_type": "x509", "key": CERT,
        "trust": "authority"});
    let login = attempt();
    w.asks("servers.host_key", &session, &database, &login, trust)
        .await;
    let prompt = json!({"prompt": "postgres"});
    let given = w
        .asks("servers.secret", &session, &database, &login, prompt)
        .await;
    assert_eq!(given["result"]["secret"], OTHER_PASSWORD);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_own_and_a_granted_server_never_share_a_name() {
    let mut w = world().await;
    let lent = w.trusted("lent").await;
    let session = w.agent().await;
    w.own(&session, "own").await;
    w.lend(&session, &[&lent]);

    let save = json!({"session_id": session, "server": ssh("LENT")});
    let (code, message, field) = w.refused("servers.save", save).await;
    assert_eq!((code, field), (CONFLICT, json!("name")), "{message}");

    let renamed = json!({"server": with(ssh("Own"), json!({"id": lent}))});
    let (code, message, field) = w.refused("saved_servers.save", renamed.clone()).await;
    assert_eq!((code, field), (CONFLICT, json!("name")), "{message}");
    assert_eq!(w.saved(&lent).await["name"], "lent");

    // One that has the name already is not lent, and nothing is lent beside it.
    let same = w.save(ssh("own"), None).await;
    let both = [lent.clone(), same];
    let refused = w.engine().grant_saved_servers(&session, &both).unwrap_err();
    assert_eq!(refused.code, CONFLICT);
    assert_eq!(names(&w.list(&session).await), ["own", "lent"]);

    // Without the grant the names have nothing to do with each other.
    w.engine().end_saved_grants(&session).unwrap();
    w.own(&session, "lent").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_run_needs_from_the_owner_is_named_before_it() {
    let mut w = world().await;
    let id = w.save(ssh("db1"), Some(PASSWORD)).await;
    let engine = w.engine();
    let text = |id: &str| {
        let problem = engine.saved_servers_problem(&[id.to_string()]).unwrap();
        problem.map(|p| p.text).unwrap_or_default()
    };
    assert!(text(&id).starts_with("db1: "), "{}", text(&id));
    let client = w.trying(&id).await;
    w.offer(BOOK, &id, &attempt(), KEY_A).await;
    w.let_go(client).await;
    assert_eq!(text(&id), "db1: Check the server's key.");
    w.accept(&id).await;
    assert_eq!(text(&id), "");
    let params = json!({"server": with(ssh("db1"), json!({"id": id})), "forget_secret": true});
    w.rig.ok("saved_servers.save", params).await;
    assert_eq!(
        text(&id),
        "db1: No password is saved. Enter one in Settings."
    );
    w.rig.ok("saved_servers.remove", json!({"id": id})).await;
    assert_eq!(
        text(&id),
        "A chosen connection is not in Settings any more."
    );
}
