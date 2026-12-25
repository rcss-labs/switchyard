//! A Yumdrake server and a key store that are stand-ins, for what agents are given of it.
#![allow(dead_code)]

use super::direct::{rig_on, Rig, Services};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};

pub const SERVER: &str = "https://yum.example.com";
/// The owner's own token, which fills the Inbox.
pub const OWNERS: &str = "good-owners-token-1a2b";
pub const AGENTS: &str = "good-agents-token-3c4d";

#[derive(Default)]
pub struct Yumdrake {
    pub down: AtomicBool,
    pub revoked: AtomicBool,
    pub asked: AtomicUsize,
    /// Something in front of the server answers every request itself.
    pub gateway: Mutex<Option<(u16, &'static str)>>,
}

#[async_trait]
impl HttpClient for Yumdrake {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        if let Some((status, body)) = *self.gateway.lock().unwrap() {
            if request.url.ends_with("/api/v1/me") {
                self.asked.fetch_add(1, Ordering::SeqCst);
            }
            return Ok(HttpResponse {
                status,
                headers: Vec::new(),
                body: body.as_bytes().to_vec(),
            });
        }
        if !request.url.ends_with("/api/v1/me") {
            return Ok(HttpResponse::json(200, &json!({"runs": []})));
        }
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.down.load(Ordering::SeqCst) {
            return Err(IntakeError::Transport("connection refused".into()));
        }
        if self.revoked.load(Ordering::SeqCst) {
            let body = json!({"error": {"message": "invalid token"}});
            return Ok(HttpResponse::json(401, &body));
        }
        let own = request.header_value("authorization") == Some(&format!("Bearer {OWNERS}"));
        let (id, token) = if own { (7, 1) } else { (9, 2) };
        let body = json!({"id": id, "name": "Somebody",
            "token": {"id": token, "read_only": true, "access": "all"}});
        Ok(HttpResponse::json(200, &body))
    }
}

#[derive(Default)]
pub struct Keychain {
    items: Mutex<HashMap<(String, String), Secret>>,
    /// The agents' token cannot be read.
    pub locked: AtomicBool,
    /// How often the agents' token was read.
    pub read: AtomicUsize,
}

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        if account == "yumdrake_agents" {
            self.read.fetch_add(1, Ordering::SeqCst);
            if self.locked.load(Ordering::SeqCst) {
                return Err(KeychainError("the key store is locked".into()));
            }
        }
        let key = (service.to_string(), account.to_string());
        Ok(self.items.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        let key = (service.to_string(), account.to_string());
        Ok(self.items.lock().unwrap().contains_key(&key))
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.items.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.items.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(44),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

pub struct Stand {
    pub server: Arc<Yumdrake>,
    pub keychain: Arc<Keychain>,
}

impl Stand {
    pub fn new() -> (Stand, Services) {
        let stand = Stand {
            server: Arc::default(),
            keychain: Arc::default(),
        };
        let broker = Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(stand.keychain.clone());
        let services: Services = (Arc::new(broker), stand.server.clone());
        (stand, services)
    }
}

pub async fn rig(tweak: impl FnOnce(&mut CoreConfig)) -> (Rig, Stand) {
    let (stand, services) = Stand::new();
    (rig_on(tweak, Some(services)).await, stand)
}

impl Rig {
    pub async fn connect_yumdrake(&mut self, name: &str, server: &str, token: &str) -> Value {
        let params = json!({"name": name, "site": server, "token": token});
        self.ok("connectors.connect", params).await
    }

    pub async fn yumdrake_entry(&mut self, method: &str) -> Value {
        let params = json!({"name": "yumdrake_agents"});
        match method {
            "connectors.check" => self.ok(method, params).await,
            _ => {
                let list = self.ok("connectors.list", Value::Null).await;
                let entry = list
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["name"] == "yumdrake_agents");
                entry.unwrap().clone()
            }
        }
    }
}
