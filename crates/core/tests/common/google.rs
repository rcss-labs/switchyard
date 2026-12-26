//! A stand-in of Google's token address for `FakeHttp`, and a Core with a key store that is a
//! stand-in too.
//!
//! [`Google::answer`] answers only the token address and gives `None` for every other request, so
//! a stand-in of the calendar is put behind it (see [`Google::http`]) and asks
//! [`Google::account_of`] whose access token a request carries.
#![allow(dead_code)]

use crate::common::direct::{rig_on, Rig, Services};
use async_trait::async_trait;
use base64::Engine as _;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};

pub const CLIENT: &str = "123456789012-example.apps.googleusercontent.com";
pub const CLIENT_SECRET: &str = "GOCSPX-marker-client-secret";
pub const EVENTS_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events.readonly";
pub const LIST_SCOPE: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";

struct Code {
    client: String,
    account: String,
    challenge: String,
    redirect: String,
}

#[derive(Default)]
struct State {
    /// The secret of each client, when it has one.
    clients: HashMap<String, Option<String>>,
    codes: HashMap<String, Code>,
    /// Refresh token to (client, account).
    refresh: HashMap<String, (String, String)>,
    /// Access token to account.
    access: HashMap<String, String>,
    /// `None`: both.
    scopes: Option<Vec<String>>,
    failure: Option<(u16, String)>,
    /// The sentence of a refusal, in place of the error's name.
    says: Option<String>,
    lasts: Option<u64>,
    requests: usize,
    /// The form of every request.
    forms: Vec<BTreeMap<String, String>>,
    made: usize,
}

impl State {
    fn mint(&mut self, kind: &str) -> String {
        self.made += 1;
        format!("{kind}-marker-{}", self.made)
    }
}

#[derive(Default)]
pub struct Google {
    state: Mutex<State>,
    unreachable: AtomicBool,
    /// `true`: answers are kept back.
    holding: tokio::sync::watch::Sender<bool>,
    waiting: AtomicUsize,
}

fn refused(status: u16, error: &str) -> HttpResponse {
    HttpResponse::json(status, &json!({"error": error, "error_description": error}))
}

fn form_of(request: &HttpRequest) -> BTreeMap<String, String> {
    let body = String::from_utf8(request.body.clone().unwrap_or_default()).unwrap();
    let mut url = reqwest::Url::parse("http://form.invalid/").unwrap();
    url.set_query(Some(&body));
    url.query_pairs().into_owned().collect()
}

impl Google {
    pub fn new() -> Arc<Google> {
        let google = Arc::new(Google::default());
        google.client(CLIENT, Some(CLIENT_SECRET));
        google
    }

    pub fn client(&self, id: &str, secret: Option<&str>) {
        let secret = secret.map(str::to_string);
        self.state.lock().unwrap().clients.insert(id.into(), secret);
    }

    /// What the browser brings back after the owner agreed.
    pub fn code(&self, client: &str, account: &str, challenge: &str, redirect: &str) -> String {
        let mut state = self.state.lock().unwrap();
        let code = state.mint("code");
        let kept = Code {
            client: client.into(),
            account: account.into(),
            challenge: challenge.into(),
            redirect: redirect.into(),
        };
        state.codes.insert(code.clone(), kept);
        code
    }

    pub fn refresh_token(&self, client: &str, account: &str) -> String {
        let mut state = self.state.lock().unwrap();
        let token = state.mint("refresh");
        let of = (client.to_string(), account.to_string());
        state.refresh.insert(token.clone(), of);
        token
    }

    /// The login is over: Google answers `invalid_grant` for it.
    pub fn end(&self, refresh: &str) {
        self.state.lock().unwrap().refresh.remove(refresh);
    }

    /// What the owner agrees to.
    pub fn grant(&self, scopes: &[&str]) {
        let scopes = scopes.iter().map(|s| s.to_string()).collect();
        self.state.lock().unwrap().scopes = Some(scopes);
    }

    /// Every request is answered with this until it is `None` again.
    pub fn fail_with(&self, failure: Option<(u16, &str)>) {
        let mut state = self.state.lock().unwrap();
        state.failure = failure.map(|(s, e)| (s, e.to_string()));
        state.says = None;
    }

    /// Like `fail_with`, with a sentence of Google's.
    pub fn fail_saying(&self, status: u16, error: &str, says: &str) {
        self.fail_with(Some((status, error)));
        self.state.lock().unwrap().says = Some(says.to_string());
    }

    /// Nothing answers at the token address. Only in a Core of [`rig_with`]; such a request is
    /// not counted.
    pub fn unreachable(&self, down: bool) {
        self.unreachable.store(down, Ordering::SeqCst);
    }

    /// Answers of the token address are made when asked and given only after `release`. Only in
    /// a Core of [`rig_with`].
    pub fn hold(&self) {
        self.holding.send_replace(true);
    }

    pub fn release(&self) {
        self.holding.send_replace(false);
    }

    /// How many answers are kept back now.
    pub fn held(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    /// How long an access token lasts, in seconds; 3599 unless said.
    pub fn lasts(&self, seconds: u64) {
        self.state.lock().unwrap().lasts = Some(seconds);
    }

    /// Requests of the token address so far.
    pub fn requests(&self) -> usize {
        self.state.lock().unwrap().requests
    }

    pub fn forms(&self) -> Vec<BTreeMap<String, String>> {
        self.state.lock().unwrap().forms.clone()
    }

    /// Whose access token the request carries.
    pub fn account_of(&self, request: &HttpRequest) -> Option<String> {
        let header = request.header_value("authorization")?;
        let token = header.strip_prefix("Bearer ")?;
        self.state.lock().unwrap().access.get(token).cloned()
    }

    /// `None` for a request that is not for the token address.
    pub fn answer(&self, request: &HttpRequest) -> Option<HttpResponse> {
        if !request.url.ends_with("/token") {
            return None;
        }
        let form = form_of(request);
        let mut state = self.state.lock().unwrap();
        state.requests += 1;
        state.forms.push(form.clone());
        let mut response = Self::token(&mut state, &form);
        // A refusal repeats what was sent, secrets and all: nothing of it may be shown on.
        if response.status != 200 {
            let mut body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
            let sent: Vec<String> = form.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let says = state.says.clone();
            let says = says.unwrap_or_else(|| body["error"].as_str().unwrap().to_string());
            body["error_description"] = json!(format!("{says} sent: {}", sent.join(" ")));
            response.body = body.to_string().into_bytes();
        }
        Some(response)
    }

    fn token(state: &mut State, form: &BTreeMap<String, String>) -> HttpResponse {
        if let Some((status, error)) = &state.failure {
            return refused(*status, error);
        }
        let get = |name: &str| form.get(name).cloned().unwrap_or_default();
        let client = get("client_id");
        let Some(secret) = state.clients.get(&client) else {
            return refused(401, "invalid_client");
        };
        // A client with a secret wants it; one without takes none.
        if secret.as_deref() != form.get("client_secret").map(String::as_str) {
            return refused(401, "invalid_client");
        }
        let (account, refresh) = match get("grant_type").as_str() {
            "refresh_token" => match state.refresh.get(&get("refresh_token")) {
                Some((of, account)) if *of == client => (account.clone(), None),
                _ => return refused(400, "invalid_grant"),
            },
            "authorization_code" => {
                // Taken once.
                let Some(code) = state.codes.remove(&get("code")) else {
                    return refused(400, "invalid_grant");
                };
                let hash =
                    ring::digest::digest(&ring::digest::SHA256, get("code_verifier").as_bytes());
                let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash);
                if code.client != client
                    || code.redirect != get("redirect_uri")
                    || code.challenge != challenge
                {
                    return refused(400, "invalid_grant");
                }
                let token = state.mint("refresh");
                let of = (client.clone(), code.account.clone());
                state.refresh.insert(token.clone(), of);
                (code.account, Some(token))
            }
            _ => return refused(400, "unsupported_grant_type"),
        };
        let access = state.mint("access");
        state.access.insert(access.clone(), account);
        let both = || vec![EVENTS_SCOPE.to_string(), LIST_SCOPE.to_string()];
        let mut body = json!({
            "access_token": access,
            "expires_in": state.lasts.unwrap_or(3599),
            "token_type": "Bearer",
            "scope": state.scopes.clone().unwrap_or_else(both).join(" "),
        });
        if let Some(refresh) = refresh {
            body["refresh_token"] = json!(refresh);
        }
        HttpResponse::json(200, &body)
    }

    /// The network of a Core: the token address here, everything else to `other`, and 404 for
    /// what neither knows.
    pub fn http(
        self: &Arc<Self>,
        other: impl Fn(&HttpRequest) -> Option<HttpResponse> + Send + Sync + 'static,
    ) -> FakeHttp {
        let google = self.clone();
        FakeHttp::new(move |request| {
            google
                .answer(request)
                .or_else(|| other(request))
                .unwrap_or_else(|| HttpResponse::json(404, &json!({})))
        })
    }
}

#[derive(Default)]
pub struct Keychain {
    items: Mutex<HashMap<(String, String), Secret>>,
    /// Nothing can be read or written.
    pub broken: AtomicBool,
    /// The next removal takes this long.
    pub slow_delete: Mutex<Option<Duration>>,
    /// Writes wait while this is set.
    pub hold_set: AtomicBool,
    /// A write waits now.
    pub setting: AtomicBool,
}

impl Keychain {
    fn open(&self) -> Result<(), KeychainError> {
        match self.broken.load(Ordering::SeqCst) {
            true => Err(KeychainError("the key store is locked".into())),
            false => Ok(()),
        }
    }

    pub fn value(&self, account: &str) -> Option<String> {
        let key = ("switchyard-connector".to_string(), account.to_string());
        let items = self.items.lock().unwrap();
        items.get(&key).map(|s| s.expose().to_string())
    }

    /// Takes an entry away behind Core's back.
    pub fn forget(&self, account: &str) {
        let key = ("switchyard-connector".to_string(), account.to_string());
        self.items.lock().unwrap().remove(&key);
    }

    /// The calendar's entries, by name.
    pub fn calendar_entries(&self) -> Vec<String> {
        let items = self.items.lock().unwrap();
        let mut names: Vec<String> = items
            .keys()
            .filter(|(_, account)| account.starts_with("calendar."))
            .map(|(_, account)| account.clone())
            .collect();
        names.sort();
        names
    }
}

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        self.open()?;
        let key = (service.to_string(), account.to_string());
        Ok(self.items.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        Ok(self.get(service, account)?.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        // At most half a minute, so that a failed test does not hang.
        for _ in 0..3000 {
            if !self.hold_set.load(Ordering::SeqCst) {
                break;
            }
            self.setting.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(10));
        }
        self.open()?;
        let key = (service.to_string(), account.to_string());
        self.items.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        self.open()?;
        let slow = self.slow_delete.lock().unwrap().take();
        if let Some(slow) = slow {
            std::thread::sleep(slow);
        }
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

/// `FakeHttp`, with what it cannot do: fail to answer, and answer late.
struct Net(FakeHttp, Arc<Google>);

#[async_trait]
impl HttpClient for Net {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        let token = request.url.ends_with("/token");
        let google = &self.1;
        if token && google.unreachable.load(Ordering::SeqCst) {
            return Err(IntakeError::Transport("connection refused".into()));
        }
        let response = self.0.send(request).await;
        if token && *google.holding.borrow() {
            let mut holding = google.holding.subscribe();
            google.waiting.fetch_add(1, Ordering::SeqCst);
            let _ = holding.wait_for(|held| !held).await;
            google.waiting.fetch_sub(1, Ordering::SeqCst);
        }
        response
    }
}

pub struct Stand {
    pub google: Arc<Google>,
    pub keychain: Arc<Keychain>,
}

/// A Core whose network and key store are these. `other` answers what is not the token address.
pub async fn rig_with(
    tweak: impl FnOnce(&mut CoreConfig),
    other: impl Fn(&HttpRequest) -> Option<HttpResponse> + Send + Sync + 'static,
) -> (Rig, Stand) {
    let stand = Stand {
        google: Google::new(),
        keychain: Arc::default(),
    };
    let broker = Broker::new(Arc::new(NoCommands))
        .with_platform(Platform::MacOs)
        .with_keychain(stand.keychain.clone());
    let net = Net(stand.google.http(other), stand.google.clone());
    let http = Arc::new(net);
    let services: Services = (Arc::new(broker), http);
    (rig_on(tweak, Some(services)).await, stand)
}

pub async fn rig() -> (Rig, Stand) {
    rig_with(|_| {}, |_| None).await
}
