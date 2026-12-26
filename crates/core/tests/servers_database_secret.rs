//! Who gets the password of a database, and what the check of its login says. Databases cannot
//! be saved yet, so a test saves an SSH server and writes the database into its stored row.

mod common;

use common::direct::{error, id_of, notices, rig_on, RemoteHost, Rig, Services, Yard};
use common::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::StoredServer;

const PASSWORD: &str = "database-password-4a7c";
const CERT: &str = "MIIBfirstcertificate";
const OTHER_CERT: &str = "MIIBsecondcertificat";
const CA: [&str; 2] = ["MIIBauthorityone", "MIIBauthoritytwo"];
const REFUSED: i64 = error_code::CREDENTIALS_UNAVAILABLE;
const NOT_FOUND: i64 = error_code::NOT_FOUND;
const INVALID: i64 = error_code::INVALID_PARAMS;

#[derive(Default)]
struct Keychain(Mutex<HashMap<(String, String), Secret>>);

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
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
    yards: Vec<Yard>,
}

async fn world_with(tweak: impl FnOnce(&mut CoreConfig)) -> World {
    let broker = Broker::new(Arc::new(NoCommands))
        .with_platform(Platform::MacOs)
        .with_keychain(Arc::new(Keychain::default()));
    let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
    let services: Services = (Arc::new(broker), Arc::new(http));
    World {
        rig: rig_on(tweak, Some(services)).await,
        yards: Vec::new(),
    }
}

async fn world() -> World {
    world_with(|_| {}).await
}

fn attempt() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{:032x}", NEXT.fetch_add(1, Ordering::SeqCst))
}

fn report(reads_only: bool, findings: &[&str]) -> Value {
    json!({"reads_only": reads_only, "findings": findings})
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

    async fn server(&mut self, session: &str, id: &str) -> Value {
        let list = self
            .rig
            .ok("servers.list", json!({"session_id": session}))
            .await;
        let servers = list["servers"].as_array().unwrap();
        servers.iter().find(|s| s["id"] == id).unwrap().clone()
    }

    /// An SSH or RDP server with a password, as the owner saves it.
    async fn plain(&mut self, session: &str, name: &str, protocol: &str) -> String {
        let params = json!({"session_id": session, "secret": PASSWORD, "server": {
            "name": name, "protocol": protocol, "address": "db.internal", "user": "agent_ro",
            "auth": "password"}});
        let list = self.rig.ok("servers.save", params).await;
        let servers = list["servers"].as_array().unwrap();
        let saved = servers.iter().find(|s| s["name"] == name).unwrap();
        saved["id"].as_str().unwrap().to_string()
    }

    fn rewrite(&self, session: &str, id: &str, change: impl FnOnce(&mut Value)) {
        let store = self.rig.store();
        let rows = store.servers_of(session).unwrap();
        let row = rows.into_iter().find(|row| row.id == id).unwrap();
        let mut data: Value = serde_json::from_str(&row.data).unwrap();
        change(&mut data);
        let data = data.to_string();
        store.put_server(&StoredServer { data, ..row }).unwrap();
    }

    async fn database(&mut self, session: &str, name: &str, protocol: &str, mode: &str) -> String {
        let id = self.plain(session, name, "ssh").await;
        self.rewrite(session, &id, |data| {
            data["server"]["protocol"] = json!(protocol);
            data["server"]["database"] = json!("shop");
            data["server"]["tls"] = json!({"mode": mode});
            if mode == "ca" {
                data["ca"] = json!(CA);
            }
        });
        id
    }

    fn sso(&self, session: &str, id: &str) {
        self.rewrite(session, id, |data| {
            data["server"]["auth"] = json!("aws_sso");
            data["server"]["aws"] = json!({"profile": "admin", "region": "eu-west-1"});
            data["server"]["has_secret"] = json!(false);
            data.as_object_mut().unwrap().remove("entry");
        });
    }

    /// `servers.host_key` with what `extra` adds: the answer as it is.
    async fn shows(&mut self, session: &str, id: &str, attempt: &str, extra: Value) -> Value {
        let revision = self.server(session, id).await["revision"].clone();
        let mut params = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt, "asked": "db.internal:5432"});
        let all = params.as_object_mut().unwrap();
        all.extend(extra.as_object().unwrap().clone());
        self.rig.client.call(1, "servers.host_key", params).await
    }

    /// A certificate that `yard` verified against the chosen authority.
    async fn verified(&mut self, session: &str, id: &str, attempt: &str, cert: &str) {
        let extra = json!({"key_type": "x509", "key": cert, "trust": "authority"});
        let answer = self.shows(session, id, attempt, extra).await;
        assert!(answer.get("error").is_none(), "{answer}");
    }

    /// What `yard` does for the mode before it logs in.
    async fn connected(&mut self, session: &str, id: &str, attempt: &str) {
        let extra = match self.server(session, id).await["tls"]["mode"].as_str() {
            Some("none") => json!({"trust": "none"}),
            Some("pinned") => json!({"key_type": "x509", "key": CERT}),
            _ => json!({"key_type": "x509", "key": CERT, "trust": "authority"}),
        };
        let answer = self.shows(session, id, attempt, extra).await;
        assert!(answer.get("error").is_none(), "{answer}");
    }

    async fn ask(
        &mut self,
        session: &str,
        id: &str,
        attempt: &str,
        prompt: &str,
    ) -> Result<String, (i64, String)> {
        let revision = self.server(session, id).await["revision"].clone();
        let params = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt, "prompt": prompt});
        let answer = self.rig.client.call(1, "servers.secret", params).await;
        match answer.get("error") {
            Some(_) => Err(error(&answer)),
            None => Ok(answer["result"]["secret"].as_str().unwrap().to_string()),
        }
    }

    async fn code(&mut self, session: &str, id: &str, attempt: &str) -> Result<String, i64> {
        let prompt = self.server(session, id).await["protocol"].clone();
        let got = self
            .ask(session, id, attempt, prompt.as_str().unwrap())
            .await;
        got.map_err(|(code, _)| code)
    }

    /// An attempt that got the password of a Postgres or MongoDB.
    async fn given(&mut self, session: &str, id: &str) -> String {
        let attempt = attempt();
        self.connected(session, id, &attempt).await;
        assert_eq!(self.code(session, id, &attempt).await, Ok(PASSWORD.into()));
        attempt
    }

    async fn ended(
        &mut self,
        session: &str,
        id: &str,
        attempt: &str,
        outcome: &str,
        extra: Value,
    ) -> bool {
        let revision = self.server(session, id).await["revision"].clone();
        let mut params = json!({"session_id": session, "id": id, "attempt": attempt,
            "revision": revision, "outcome": outcome});
        let all = params.as_object_mut().unwrap();
        all.extend(extra.as_object().unwrap().clone());
        let answer = self.rig.ok("servers.result", params).await;
        answer["logged_in"].as_bool().unwrap()
    }

    async fn checked(&mut self, session: &str, id: &str, attempt: &str, access: Value) {
        self.ended(session, id, attempt, "ok", json!({"access": access}))
            .await;
    }

    async fn try_it(&mut self, session: &str, id: &str) {
        let params = json!({"session_id": session, "id": id});
        self.rig.ok("servers.try", params).await;
    }

    async fn listener(&self) -> Client {
        let mut listener = Client::connect(&self.rig.cfg.socket_path).await;
        listener.call(1, "events.subscribe", json!({})).await;
        listener
    }
}

#[tokio::test]
async fn a_ca_database_gives_the_secret_after_a_verified_certificate() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "ca").await;
    let a = attempt();
    let answer = w.shows(&s, &id, &a, json!({})).await;
    let lines: Vec<String> = CA
        .iter()
        .map(|c| format!("db.internal:5432 x509-ca {c}"))
        .collect();
    assert_eq!(answer["result"]["lines"], json!(lines), "{answer}");
    w.verified(&s, &id, &a, CERT).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["host_key"]["state"], "accepted");
    assert_eq!(server["host_key"]["accepted"]["key_type"], "x509");
    assert!(server["host_key"].get("offered").is_none(), "{server}");
    assert_eq!(w.code(&s, &id, &a).await, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn without_the_trust_call_nothing_is_given() {
    let mut w = world().await;
    let s = w.agent().await;
    for (name, mode) in [("a", "ca"), ("b", "public"), ("c", "none")] {
        let id = w.database(&s, name, "postgres", mode).await;
        // Nothing yet, and nothing after another connection verified the server.
        for round in 0..2 {
            let a = attempt();
            let answer = w.shows(&s, &id, &a, json!({})).await;
            assert!(answer.get("error").is_none(), "{answer}");
            assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED), "{mode} {round}");
            let other = attempt();
            w.connected(&s, &id, &other).await;
        }
    }
    let server = w.database(&s, "d", "postgres", "none").await;
    w.connected(&s, &server, &attempt()).await;
    let server = w.server(&s, &server).await;
    assert_eq!(server["host_key"]["state"], "accepted");
    assert!(server["host_key"].get("accepted").is_none(), "{server}");
}

/// A key without the trust call would be an offer that the owner could accept, and the password
/// would then go to a certificate that nobody verified against the authority.
#[tokio::test]
async fn an_authority_is_not_replaced_by_an_offer() {
    let mut w = world().await;
    let s = w.agent().await;
    for (name, mode) in [("a", "ca"), ("b", "public"), ("c", "none")] {
        let id = w.database(&s, name, "postgres", mode).await;
        let before = w.server(&s, &id).await;
        let offer = json!({"key_type": "x509", "key": CERT});
        let answer = w.shows(&s, &id, &attempt(), offer).await;
        assert_eq!(error(&answer).0, INVALID, "{mode}: {answer}");
        assert_eq!(w.server(&s, &id).await, before, "{mode}");
    }
    let id = w.database(&s, "d", "postgres", "none").await;
    w.rewrite(&s, &id, |data| {
        data["server"].as_object_mut().unwrap().remove("tls");
    });
    let a = attempt();
    w.shows(&s, &id, &a, json!({"trust": "none"})).await;
    assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
}

#[tokio::test]
async fn trust_is_refused_where_the_owner_pins() {
    let mut w = world().await;
    let s = w.agent().await;
    let pinned = w.database(&s, "pinned", "postgres", "pinned").await;
    let public = w.database(&s, "public", "postgres", "public").await;
    let none = w.database(&s, "none", "mongodb", "none").await;
    let ssh = w.plain(&s, "ssh", "ssh").await;
    let rdp = w.plain(&s, "rdp", "rdp").await;
    let authority = json!({"key_type": "x509", "key": CERT, "trust": "authority"});
    let no_key = json!({"trust": "none"});
    let cases = [
        (&pinned, &authority),
        (&pinned, &no_key),
        (&ssh, &authority),
        (&ssh, &no_key),
        (&rdp, &authority),
        (&rdp, &no_key),
        (&public, &no_key),
        (&none, &authority),
        (&public, &json!({"trust": "authority"})),
        (
            &public,
            &json!({"key_type": "ssh-ed25519", "key": CERT, "trust": "authority"}),
        ),
        (
            &none,
            &json!({"key_type": "x509", "key": CERT, "trust": "none"}),
        ),
        (
            &public,
            &json!({"key_type": "x509", "key": CERT, "trust": "owner"}),
        ),
    ];
    for (id, extra) in cases {
        let before = w.server(&s, id).await;
        let a = attempt();
        let answer = w.shows(&s, id, &a, extra.clone()).await;
        assert_eq!(error(&answer).0, INVALID, "{extra} {answer}");
        assert_eq!(w.server(&s, id).await, before, "{extra}");
        assert_eq!(w.code(&s, id, &a).await, Err(REFUSED), "{extra}");
    }
}

#[tokio::test]
async fn a_pinned_database_is_an_rdp_certificate() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "pinned").await;
    let offer = |key: &str| json!({"key_type": "x509", "key": key});
    let a = attempt();
    w.shows(&s, &id, &a, offer(CERT)).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["host_key"]["state"], "offered");
    assert_eq!(server["state"], "needs_you");
    assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
    let print = server["host_key"]["offered"]["fingerprint"].clone();
    let params = json!({"session_id": s, "id": id, "fingerprint": print});
    w.rig.ok("servers.accept_key", params).await;

    let a = attempt();
    let answer = w.shows(&s, &id, &a, json!({})).await;
    let line = format!("db.internal:5432 x509 {CERT}");
    assert_eq!(answer["result"]["lines"], json!([line]), "{answer}");
    w.shows(&s, &id, &a, offer(CERT)).await;
    assert_eq!(w.code(&s, &id, &a).await, Ok(PASSWORD.into()));

    let a = attempt();
    w.shows(&s, &id, &a, offer(OTHER_CERT)).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["host_key"]["state"], "changed");
    assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
}

#[tokio::test]
async fn another_certificate_under_the_same_authority_needs_nobody() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    let first = attempt();
    w.verified(&s, &id, &first, CERT).await;
    let before = w.server(&s, &id).await;
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let mut listener = w.listener().await;
    // The same one again is no change.
    w.verified(&s, &id, &attempt(), CERT).await;
    assert_eq!(w.server(&s, &id).await, before);
    let second = attempt();
    w.verified(&s, &id, &second, OTHER_CERT).await;
    let after = w.server(&s, &id).await;
    assert_eq!(after["host_key"]["state"], "accepted");
    assert_ne!(
        after["host_key"]["accepted"]["fingerprint"],
        before["host_key"]["accepted"]["fingerprint"]
    );
    let mut events = 0;
    while let Ok(Some(message)) =
        tokio::time::timeout(std::time::Duration::from_millis(1500), listener.recv()).await
    {
        events += usize::from(message.to_string().contains("servers_changed"));
    }
    assert_eq!(events, 1);
    // Each connection keeps the certificate it showed itself.
    assert_eq!(w.code(&s, &id, &first).await, Ok(PASSWORD.into()));
    assert_eq!(w.code(&s, &id, &second).await, Ok(PASSWORD.into()));
    // Two certificates in one connection are not one server.
    let both = attempt();
    w.verified(&s, &id, &both, CERT).await;
    w.verified(&s, &id, &both, OTHER_CERT).await;
    assert_eq!(w.code(&s, &id, &both).await, Err(REFUSED));
}

#[tokio::test]
async fn the_prompt_is_the_protocol() {
    let mut w = world().await;
    let s = w.agent().await;
    let postgres = w.database(&s, "orders", "postgres", "public").await;
    let mongo = w.database(&s, "events", "mongodb", "public").await;
    for (id, right, wrong) in [
        (
            &postgres,
            "postgres",
            ["rdp", "password:", "mongodb", "Postgres", "postgres "],
        ),
        (
            &mongo,
            "mongodb",
            ["rdp", "password:", "postgres", "MongoDB", ""],
        ),
    ] {
        for prompt in wrong {
            let a = attempt();
            w.connected(&s, id, &a).await;
            let got = w.ask(&s, id, &a, prompt).await;
            let not = (REFUSED, "This question is not answered.".to_string());
            assert_eq!(got, Err(not), "{prompt}");
        }
        let a = attempt();
        w.connected(&s, id, &a).await;
        assert_eq!(w.ask(&s, id, &a, right).await, Ok(PASSWORD.into()));
    }
}

#[tokio::test]
async fn once_for_an_attempt_and_only_for_the_same_revision() {
    let mut w = world().await;
    let s = w.agent().await;
    for (name, mode) in [("a", "ca"), ("b", "none"), ("c", "public")] {
        let id = w.database(&s, name, "postgres", mode).await;
        let a = w.given(&s, &id).await;
        assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED), "{mode}");
        let old = attempt();
        w.connected(&s, &id, &old).await;
        w.rewrite(&s, &id, |data| data["server"]["revision"] = json!(9));
        assert_eq!(w.code(&s, &id, &old).await, Err(REFUSED), "{mode}");
    }
}

#[tokio::test]
async fn a_login_that_can_write_is_held_back() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "events", "mongodb", "public").await;
    let mut listener = w.listener().await;
    let early = attempt();
    w.connected(&s, &id, &early).await;
    let a = w.given(&s, &id).await;
    w.checked(
        &s,
        &id,
        &a,
        report(false, &["It may insert in \"events\"."]),
    )
    .await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["state"], "needs_you", "{server}");
    assert_eq!(server["problem"]["kind"], "can_write");
    assert_eq!(
        server["problem"]["text"],
        "This login can write: It may insert in \"events\". Use a login that can only read."
    );
    assert_eq!(server["access"]["reads_only"], false);
    assert!(server["access"]["checked_at"].is_string());
    let said = notices(&mut listener, "server_needs_you", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let held = (REFUSED, "This login can write.".to_string());
    assert_eq!(w.ask(&s, &id, &early, "mongodb").await, Err(held.clone()));
    let next = attempt();
    w.connected(&s, &id, &next).await;
    assert_eq!(w.ask(&s, &id, &next, "mongodb").await, Err(held));
    // No later word of a connection lifts it.
    w.checked(&s, &id, &a, report(true, &[])).await;
    assert_eq!(w.server(&s, &id).await["access"]["reads_only"], false);

    w.try_it(&s, &id).await;
    let server = w.server(&s, &id).await;
    assert!(server.get("access").is_none(), "{server}");
    assert_ne!(server["problem"]["kind"], "can_write", "{server}");
    let a = w.given(&s, &id).await;
    w.checked(&s, &id, &a, report(true, &[])).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["state"], "ready", "{server}");
    assert_eq!(server["access"]["reads_only"], true);
    assert!(server["access"]["checked_at"].is_string());
}

/// What restricts is heard also from a login that asked for nothing, and after an `ok`.
#[tokio::test]
async fn a_login_that_can_write_is_said_in_every_order() {
    let mut w = world().await;
    let s = w.agent().await;
    let unasked = w.database(&s, "a", "postgres", "public").await;
    let a = attempt();
    w.connected(&s, &unasked, &a).await;
    w.checked(&s, &unasked, &a, report(false, &[])).await;
    let later = w.database(&s, "b", "postgres", "public").await;
    let b = w.given(&s, &later).await;
    w.ended(&s, &later, &b, "ok", json!({})).await;
    w.checked(&s, &later, &b, report(false, &[])).await;
    for id in [unasked, later] {
        let server = w.server(&s, &id).await;
        assert_eq!(server["problem"]["kind"], "can_write", "{server}");
        assert_eq!(
            server["problem"]["text"],
            "This login can write. Use a login that can only read."
        );
        let a = attempt();
        w.connected(&s, &id, &a).await;
        assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
    }
}

#[tokio::test]
async fn an_ok_of_a_new_connection_does_not_lift_can_write() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    w.sso(&s, &id);
    let a = attempt();
    w.connected(&s, &id, &a).await;
    w.checked(&s, &id, &a, report(false, &[])).await;
    let held = w.server(&s, &id).await;
    assert_eq!(held["problem"]["kind"], "can_write", "{held}");
    let next = attempt();
    w.connected(&s, &id, &next).await;
    w.checked(&s, &id, &next, report(true, &[])).await;
    let after = w.server(&s, &id).await;
    for field in ["state", "problem", "access", "worked_at"] {
        assert_eq!(after[field], held[field], "{field}: {after}");
    }
}

#[tokio::test]
async fn a_login_that_was_not_asked_for_a_password_still_says_what_it_may() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    let a = attempt();
    w.connected(&s, &id, &a).await;
    w.checked(&s, &id, &a, report(true, &["dblink is installed."]))
        .await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["access"]["reads_only"], true, "{server}");
    assert_eq!(
        server["access"]["findings"],
        json!(["dblink is installed."])
    );
    assert_eq!(server["problem"]["kind"], "reached", "{server}");
}

#[tokio::test]
async fn a_late_refusal_does_not_replace_can_write() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    // Core is asked for no secret of an AWS login: every refusal of a seen server counts.
    w.sso(&s, &id);
    let first = attempt();
    w.connected(&s, &id, &first).await;
    w.checked(&s, &id, &first, report(false, &[])).await;
    let held = w.server(&s, &id).await;
    let parallel = attempt();
    w.connected(&s, &id, &parallel).await;
    w.ended(&s, &id, &parallel, "refused", json!({})).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["problem"], held["problem"], "{server}");
}

/// A Core from before databases keeps `access`, which it does not know, on a row it turns
/// into SSH.
#[tokio::test]
async fn what_was_found_of_a_database_does_not_hold_an_ssh_server() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.plain(&s, "box", "ssh").await;
    w.rewrite(&s, &id, |data| {
        data["server"]["access"] = json!({"checked_at": "2026-12-26T10:00:00Z",
            "reads_only": false, "findings": []});
    });
    let offer = json!({"key_type": "ssh-ed25519", "key": CERT});
    w.shows(&s, &id, &attempt(), offer.clone()).await;
    let print = w.server(&s, &id).await["host_key"]["offered"]["fingerprint"].clone();
    let params = json!({"session_id": s, "id": id, "fingerprint": print});
    w.rig.ok("servers.accept_key", params).await;
    let a = attempt();
    w.shows(&s, &id, &a, offer).await;
    let got = w.ask(&s, &id, &a, "password:").await;
    assert_eq!(got, Ok(PASSWORD.into()));
}

#[tokio::test]
async fn access_is_believed_only_from_an_attempt_that_logged_in() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "ca").await;
    w.verified(&s, &id, &attempt(), CERT).await;
    let before = w.server(&s, &id).await;
    for reads_only in [true, false] {
        // Never showed the certificate.
        let a = attempt();
        w.checked(&s, &id, &a, report(reads_only, &[])).await;
        // Showed it, asked and got nothing.
        let b = attempt();
        w.connected(&s, &id, &b).await;
        assert!(w.ask(&s, &id, &b, "rdp").await.is_err());
        w.checked(&s, &id, &b, report(reads_only, &[])).await;
        assert_eq!(w.server(&s, &id).await, before);
    }
}

#[tokio::test]
async fn findings_are_cut_and_plain() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    let a = w.given(&s, &id).await;
    let long = format!("a\u{1b}[31m\n\u{0}\u{202e}{}", "x".repeat(400));
    let findings = vec![long.as_str(); 30];
    w.checked(&s, &id, &a, report(false, &findings)).await;
    let server = w.server(&s, &id).await;
    let kept = server["access"]["findings"].as_array().unwrap();
    assert_eq!(kept.len(), 20);
    let plain = |text: &str| !text.chars().any(|c| c.is_control() || c == '\u{202e}');
    for finding in kept {
        let finding = finding.as_str().unwrap();
        assert!(
            finding.chars().count() <= 120 && plain(finding),
            "{finding:?}"
        );
    }
    let text = server["problem"]["text"].as_str().unwrap();
    assert!(text.chars().count() <= 300 && plain(text), "{text:?}");
    assert!(text.ends_with("Use a login that can only read."), "{text}");
}

#[tokio::test]
async fn a_refused_database_login_is_one_hold() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    let a = w.given(&s, &id).await;
    w.ended(&s, &id, &a, "refused", json!({})).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["problem"]["kind"], "refused");
    assert_eq!(server["problem"]["text"], "The database refused the login.");
    for _ in 0..10 {
        let a = attempt();
        w.connected(&s, &id, &a).await;
        assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
    }
}

#[tokio::test]
async fn an_expired_aws_login_holds_nothing_back() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "billing", "postgres", "public").await;
    w.sso(&s, &id);
    let expired = "The AWS login of admin has expired. Run `aws sso login --profile admin` on \
                   this computer.";
    for (detail, text) in [
        (json!({}), expired),
        (json!({"detail": "profile"}), "admin is not an SSO profile."),
    ] {
        let a = attempt();
        w.connected(&s, &id, &a).await;
        w.ended(&s, &id, &a, "aws_login", detail).await;
        let server = w.server(&s, &id).await;
        assert_eq!(server["state"], "unreachable", "{server}");
        assert_eq!(
            server["problem"],
            json!({"kind": "aws_login", "text": text})
        );
    }
    // Core has no password for it, whatever is asked.
    let a = attempt();
    w.connected(&s, &id, &a).await;
    assert_eq!(w.code(&s, &id, &a).await, Err(REFUSED));
    w.checked(&s, &id, &a, report(true, &[])).await;
    assert_eq!(w.server(&s, &id).await["state"], "ready");
}

#[tokio::test]
async fn no_tls_says_why() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    for (detail, text) in [
        (
            "cpu",
            "The processor of this computer is too old for Switchyard's TLS.",
        ),
        ("build", "Switchyard on this computer cannot speak TLS yet."),
    ] {
        let a = attempt();
        w.ended(&s, &id, &a, "no_tls", json!({"detail": detail}))
            .await;
        let server = w.server(&s, &id).await;
        assert_eq!(server["state"], "unreachable", "{server}");
        assert_eq!(server["problem"], json!({"kind": "no_tls", "text": text}));
    }
    w.given(&s, &id).await;
}

#[tokio::test]
async fn a_finished_agents_database_loses_what_was_found() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.database(&s, "orders", "postgres", "public").await;
    w.sso(&s, &id);
    let a = attempt();
    w.connected(&s, &id, &a).await;
    w.checked(&s, &id, &a, report(false, &[])).await;
    assert_eq!(w.server(&s, &id).await["problem"]["kind"], "can_write");
    w.rig.ok("sessions.finish", json!({"id": s})).await;
    for _ in 0..200 {
        if w.server(&s, &id).await.get("access").is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let server = w.server(&s, &id).await;
    assert!(server.get("access").is_none(), "{server}");
    assert_ne!(server["problem"]["kind"], "can_write", "{server}");
}

async fn remote() -> (World, RemoteHost) {
    let mut host = None;
    let mut w = world_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    w.rig.add_host("box").await;
    (w, host.unwrap())
}

async fn told(rig: &Rig, host: &RemoteHost, id: &str) -> String {
    let mut here = Client::connect(&rig.cfg.socket_path).await;
    here.call(1, "runs.claim", json!({"session_id": id})).await;
    let mut there = host.run_socket().await;
    let launch = there.call(1, "runs.claim", json!({"session_id": id})).await;
    assert!(launch.get("error").is_none(), "{launch}");
    launch["result"].to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_are_told_of_databases_only_where_yard_can() {
    const SAID: &str = "A database is read with `";
    let (mut w, mut host) = remote().await;
    let local = id_of(&w.rig.scratch(json!({"first_prompt": "x"})).await);
    let launch = w.rig.yard(&local).await.launch();
    let text = format!("{:?}", launch.argv);
    assert!(text.contains(SAID), "{text}");
    assert!(text.contains("not whole rows of people."), "{text}");
    assert!(
        text.find("can give you servers") < text.find(SAID),
        "{text}"
    );
    for (version, is_told) in [(None, true), (Some("0.1.22"), false)] {
        host.stop_runner().await;
        w.rig.wait_host_down("box").await;
        host.version = version.map(str::to_string);
        host.start_runner();
        w.rig.wait_host("box", "connected").await;
        let id = id_of(
            &w.rig
                .scratch(json!({"host": "box", "first_prompt": "x"}))
                .await,
        );
        let text = told(&w.rig, &host, &id).await;
        assert_eq!(text.contains(SAID), is_told, "{version:?}: {text}");
    }
    // The host's Runner is the older one now.
    let id = id_of(
        &w.rig
            .scratch(json!({"host": "box", "first_prompt": "x"}))
            .await,
    );
    let database = w.database(&id, "orders", "postgres", "public").await;
    let params = json!({"session_id": id, "id": database});
    let (code, message) = w.rig.err("servers.try", params).await;
    assert_eq!(code, error_code::CONFLICT);
    assert_eq!(message, "Update Switchyard on box to use databases.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_of_another_host_is_not_found() {
    let (mut w, host) = remote().await;
    let here = w.agent().await;
    let store = w.rig.store();
    for (id, computer) in [("s-box", "box"), ("s-far", "other")] {
        let mut session = store.get_session(&here).unwrap().unwrap();
        session.id = id.into();
        session.host = computer.into();
        store.upsert_session(&session).unwrap();
    }
    let theirs = w.database("s-far", "orders", "postgres", "public").await;
    let local = w.database(&here, "orders", "postgres", "public").await;
    let mut yard = Client::connect(&host.run_dir.join("agent.sock")).await;
    for (session, id) in [("s-far", &theirs), (here.as_str(), &local)] {
        let of = json!({"session_id": session, "id": id, "revision": 1, "attempt": attempt()});
        for (method, extra) in [
            ("servers.secret", json!({"prompt": "postgres"})),
            (
                "servers.host_key",
                json!({"asked": "h", "key_type": "x509", "key": CERT, "trust": "authority"}),
            ),
            (
                "servers.result",
                json!({"outcome": "ok", "access": report(true, &[])}),
            ),
        ] {
            let mut params = of.clone();
            let all = params.as_object_mut().unwrap();
            all.extend(extra.as_object().unwrap().clone());
            let answer = yard.call(1, method, params).await;
            assert_eq!(error(&answer).0, NOT_FOUND, "{method} {answer}");
        }
    }
}
