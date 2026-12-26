//! `calendar.sign_in`: Google's loopback flow, against stand-ins of Google's token address, of
//! its list of calendars and of the key store. The browser is a TCP connection of the test.

mod common;
#[path = "common/google.rs"]
mod google;

use common::direct::{until, Rig};
use common::Client;
use google::{rig_with, Stand, CLIENT, CLIENT_SECRET, EVENTS_SCOPE, LIST_SCOPE};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_intake::{HttpRequest, HttpResponse};
use switchyard_secrets::{calendar_key, CALENDAR_CLIENT_KEY};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const DANA: &str = "dana@example.com";
const WORK: &str = "dana@work.example";
const TRY_AGAIN_LATER: &str = "Google cannot take the sign-in now. Try again later.";
const PAGE_CANCELLED: &str = "Sign-in was cancelled. You can close this page.";

// ---- the list of calendars ----

#[derive(Default)]
struct List {
    /// The answers, one a page; empty: Dana's own calendar.
    pages: Vec<Value>,
    /// Every request is answered with this.
    failure: Option<(u16, Value)>,
    asked: Vec<HttpRequest>,
}

fn entry(id: &str, name: &str, primary: bool) -> Value {
    json!({"id": id, "summary": name, "primary": primary})
}

fn own(account: &str) -> Value {
    json!({"items": [entry(account, "Dana", true)]})
}

impl List {
    fn answer(&mut self, request: &HttpRequest) -> Option<HttpResponse> {
        // Who reads the events of a saved account finds none.
        if request.url.contains("/events") {
            return Some(HttpResponse::json(200, &json!({"items": []})));
        }
        if !request.url.contains("/users/me/calendarList") {
            return None;
        }
        self.asked.push(request.clone());
        if let Some((status, body)) = &self.failure {
            return Some(HttpResponse::json(*status, body));
        }
        if self.pages.is_empty() {
            return Some(HttpResponse::json(200, &own(DANA)));
        }
        let page = (1..self.pages.len())
            .find(|n| request.url.contains(&format!("pageToken=page-{n}")))
            .unwrap_or(0);
        Some(HttpResponse::json(200, &self.pages[page]))
    }
}

// ---- the Core and the browser ----

struct Test {
    rig: Rig,
    stand: Stand,
    list: Arc<Mutex<List>>,
}

async fn without_client() -> Test {
    let list: Arc<Mutex<List>> = Arc::default();
    let asked = list.clone();
    let (rig, stand) = rig_with(|_| {}, move |r| asked.lock().unwrap().answer(r)).await;
    Test { rig, stand, list }
}

async fn ready() -> Test {
    let mut t = without_client().await;
    let params = json!({"client_id": CLIENT, "secret": CLIENT_SECRET});
    t.rig.ok("calendar.set_client", params).await;
    t
}

/// A sign-in that waits: its connection, the port and the address of the page.
struct SignIn {
    app: Client,
    url: String,
    port: u16,
    state: String,
    challenge: String,
    redirect: String,
}

impl Test {
    async fn begin(&self) -> SignIn {
        let mut app = Client::connect(&self.rig.cfg.socket_path).await;
        let answer = app.call(1, "calendar.sign_in", json!({})).await;
        let url = answer["result"]["url"]
            .as_str()
            .unwrap_or_else(|| panic!("no address: {answer}"))
            .to_string();
        let query: std::collections::HashMap<String, String> = reqwest::Url::parse(&url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        let redirect = query["redirect_uri"].clone();
        let port = reqwest::Url::parse(&redirect).unwrap().port().unwrap();
        assert_eq!(redirect, format!("http://127.0.0.1:{port}/callback"));
        SignIn {
            app,
            url,
            port,
            state: query["state"].clone(),
            challenge: query["code_challenge"].clone(),
            redirect,
        }
    }

    fn code(&self, s: &SignIn, account: &str) -> String {
        self.stand
            .google
            .code(CLIENT, account, &s.challenge, &s.redirect)
    }

    /// The owner agrees: the browser comes back with a code.
    async fn agree(&self, s: &SignIn, account: &str) -> String {
        let code = self.code(s, account);
        get(s.port, &format!("/callback?state={}&code={code}", s.state)).await
    }

    /// The owner agrees while Google keeps its answer back; the browser waits for its page.
    async fn agree_held(&self, s: &SignIn, account: &str) -> tokio::task::JoinHandle<String> {
        self.stand.google.hold();
        let target = format!("/callback?state={}&code={}", s.state, self.code(s, account));
        let port = s.port;
        let browser = tokio::spawn(async move { get(port, &target).await });
        until("the code is exchanged", || self.stand.google.held() == 1).await;
        browser
    }

    /// The forms that exchanged a code. Others, of access tokens, are not the sign-in's.
    fn exchanges(&self) -> Vec<std::collections::BTreeMap<String, String>> {
        let mut forms = self.stand.google.forms();
        forms.retain(|f| f["grant_type"] == "authorization_code");
        forms
    }

    async fn no_sign_in(&mut self) {
        for _ in 0..100 {
            if self.card().await.get("sign_in").is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("still told: {}", self.card().await);
    }

    async fn card(&mut self) -> Value {
        self.rig.ok("calendar.accounts", Value::Null).await
    }

    /// The sentence of the sign-in that failed.
    async fn problem(&mut self) -> String {
        for _ in 0..200 {
            let card = self.card().await;
            if card["sign_in"]["state"] == "failed" {
                return card["sign_in"]["problem"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the sign-in did not fail: {}", self.card().await);
    }

    async fn nothing_saved(&mut self) {
        let card = self.card().await;
        assert_eq!(card["accounts"], json!([]), "{card}");
        assert_eq!(
            self.stand.keychain.calendar_entries(),
            [CALENDAR_CLIENT_KEY.to_string()]
        );
    }

    fn pass(&self, seconds: i64) {
        self.rig
            .cfg
            .clock_ahead
            .fetch_add(seconds, Ordering::SeqCst);
    }
}

async fn connect(port: u16) -> std::io::Result<TcpStream> {
    TcpStream::connect(("127.0.0.1", port)).await
}

/// All that the listener answers; empty when it closed without a word.
async fn answer_of(stream: &mut TcpStream) -> String {
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(15), async {
        // An end by reset is an end too.
        let _ = stream.read_to_end(&mut answer).await;
    })
    .await
    .expect("the connection was not closed");
    String::from_utf8_lossy(&answer).into_owned()
}

async fn send(port: u16, request: &str) -> String {
    let mut stream = connect(port).await.expect("nothing listens");
    stream.write_all(request.as_bytes()).await.unwrap();
    answer_of(&mut stream).await
}

async fn get(port: u16, target: &str) -> String {
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    send(port, &request).await
}

async fn closed(port: u16) {
    for _ in 0..100 {
        if connect(port).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the port is still open");
}

fn page_of(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").map_or("", |(_, page)| page)
}

fn assert_not_found(answer: &str) {
    assert!(answer.starts_with("HTTP/1.1 404 "), "{answer}");
    assert_eq!(page_of(answer), "", "{answer}");
}

/// Takes the events that came; whether the calendar changed is among them.
async fn told(watcher: &mut Client) -> bool {
    let mut told = false;
    let wait = Duration::from_millis(300);
    while let Ok(Some(line)) = tokio::time::timeout(wait, watcher.recv_forever()).await {
        told |= line["params"]["type"] == "calendar_changed";
    }
    told
}

// ---- tests ----

#[tokio::test]
async fn a_sign_in_ends_with_an_account_and_its_token_in_the_key_store() {
    let mut t = ready().await;
    t.list.lock().unwrap().pages = vec![
        json!({"items": [entry("team@group.calendar.google.com", "Team", false)],
            "nextPageToken": "page-1"}),
        own(DANA),
    ];
    let mut watcher = Client::connect(&t.rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    let s = t.begin().await;
    assert!(
        s.url.starts_with("https://accounts.google.com/"),
        "{}",
        s.url
    );
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    assert!(told(&mut watcher).await, "not told that it began");
    let answer = t.agree(&s, DANA).await;
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
    assert_eq!(
        page_of(&answer),
        "Switchyard is connected. You can close this page."
    );
    // The page came after the account was saved.
    let card = t.card().await;
    assert!(card.get("sign_in").is_none(), "{card}");
    assert_eq!(card["accounts"][0]["account"], DANA, "{card}");
    assert_eq!(card["accounts"][0]["state"], "connected", "{card}");
    // Both pages of the list; only the own calendar is on.
    assert_eq!(
        card["accounts"][0]["calendars"],
        json!([
            {"id": "team@group.calendar.google.com", "name": "Team", "primary": false, "on": false},
            {"id": DANA, "name": "Dana", "primary": true, "on": true},
        ])
    );
    let refresh = t.stand.keychain.value(&calendar_key(DANA)).unwrap();
    assert!(refresh.starts_with("refresh-marker-"));
    let asked = t.list.lock().unwrap().asked.clone();
    assert!(asked.len() >= 2);
    for request in &asked[..2] {
        assert_eq!(t.stand.google.account_of(request).as_deref(), Some(DANA));
    }
    assert!(told(&mut watcher).await, "not told that it ended");
    // A second sign-in of the account: one entry, a new token.
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    assert_eq!(t.card().await["accounts"].as_array().unwrap().len(), 1);
    assert_ne!(
        t.stand.keychain.value(&calendar_key(DANA)).unwrap(),
        refresh
    );
}

#[tokio::test]
async fn a_slow_key_store_is_waited_for() {
    let mut t = ready().await;
    let s = t.begin().await;
    t.stand.keychain.hold_set.store(true, Ordering::SeqCst);
    let target = format!("/callback?state={}&code={}", s.state, t.code(&s, DANA));
    let port = s.port;
    let browser = tokio::spawn(async move { get(port, &target).await });
    until("the login is being written", || {
        t.stand.keychain.setting.load(Ordering::SeqCst)
    })
    .await;
    // Longer than another change of the client or an account may take.
    tokio::time::sleep(t.rig.cfg.secret_timeout + Duration::from_millis(400)).await;
    let card = t.card().await;
    assert_eq!(card["sign_in"], json!({"state": "waiting"}), "{card}");
    assert_eq!(card["accounts"], json!([]), "{card}");
    t.stand.keychain.hold_set.store(false, Ordering::SeqCst);
    let answer = browser.await.unwrap();
    assert!(answer.contains("is connected"), "{answer}");
    let card = t.card().await;
    assert!(card.get("sign_in").is_none(), "{card}");
    assert_eq!(card["accounts"][0]["account"], DANA, "{card}");
}

#[tokio::test]
async fn a_write_that_fails_is_told() {
    let mut t = ready().await;
    let s = t.begin().await;
    t.stand.keychain.hold_set.store(true, Ordering::SeqCst);
    let target = format!("/callback?state={}&code={}", s.state, t.code(&s, DANA));
    let port = s.port;
    let browser = tokio::spawn(async move { get(port, &target).await });
    until("the login is being written", || {
        t.stand.keychain.setting.load(Ordering::SeqCst)
    })
    .await;
    t.stand.keychain.broken.store(true, Ordering::SeqCst);
    t.stand.keychain.hold_set.store(false, Ordering::SeqCst);
    let answer = browser.await.unwrap();
    assert!(answer.contains("is not connected"), "{answer}");
    assert_eq!(t.problem().await, "The key store cannot be written.");
    t.nothing_saved().await;
}

#[tokio::test]
async fn a_client_removed_at_the_same_time_leaves_no_sign_in() {
    let mut t = ready().await;
    let slow = Duration::from_millis(500);
    *t.stand.keychain.slow_delete.lock().unwrap() = Some(slow);
    let disconnect = json!({"client_id": ""});
    t.rig
        .client
        .send(7, "calendar.set_client", disconnect)
        .await;
    until("the client is being removed", || {
        t.stand.keychain.slow_delete.lock().unwrap().is_none()
    })
    .await;
    let mut app = Client::connect(&t.rig.cfg.socket_path).await;
    let answer = app.call(1, "calendar.sign_in", json!({})).await;
    assert_eq!(answer["error"]["code"], -32001, "{answer}");
    assert!(t.card().await.get("sign_in").is_none());
}

#[tokio::test]
async fn a_connection_closed_while_the_code_is_exchanged_saves_nothing() {
    let mut t = ready().await;
    let s = t.begin().await;
    let browser = t.agree_held(&s, DANA).await;
    drop(s.app);
    assert_eq!(page_of(&browser.await.unwrap()), PAGE_CANCELLED);
    t.stand.google.release();
    t.no_sign_in().await;
    t.nothing_saved().await;
    assert!(t.list.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn a_second_sign_in_while_the_code_is_exchanged_saves_nothing_of_the_first() {
    let mut t = ready().await;
    let first = t.begin().await;
    let browser = t.agree_held(&first, DANA).await;
    let second = t.begin().await;
    assert_eq!(page_of(&browser.await.unwrap()), PAGE_CANCELLED);
    t.stand.google.release();
    // The second waits, and nothing is said about the first.
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    t.nothing_saved().await;
    assert!(t.agree(&second, DANA).await.contains("is connected"));
}

#[tokio::test]
async fn a_client_that_changed_while_the_code_was_exchanged_saves_nothing() {
    let mut t = ready().await;
    let s = t.begin().await;
    let browser = t.agree_held(&s, DANA).await;
    // No call changes the client while a sign-in waits.
    let other = "9-other.apps.googleusercontent.com";
    let (code, why) = t
        .rig
        .err("calendar.set_client", json!({"client_id": other}))
        .await;
    assert_eq!(code, -32005, "{why}");
    // So the file is changed behind Core's back.
    let file = t.rig.cfg.data_dir.join("calendar.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace(CLIENT, other)).unwrap();
    let core = t.rig.core.as_ref().unwrap();
    core.engine.calendar_read_file_again();
    t.stand.google.release();
    assert!(browser.await.unwrap().contains("is not connected"));
    assert_eq!(t.problem().await, "Sign in again: the client changed.");
    t.nothing_saved().await;
}

#[tokio::test]
async fn nothing_that_was_sent_is_in_googles_sentence() {
    let mut t = ready().await;
    // The secret lies across the 200th character.
    let message = format!("{} {CLIENT_SECRET}", "x".repeat(190));
    let error = json!({"errors": [{"reason": "domainPolicy"}], "message": message});
    t.list.lock().unwrap().failure = Some((403, json!({"error": error})));
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    let problem = t.problem().await;
    assert!(problem.starts_with("xxx"), "{problem}");
    assert!(!problem.contains("GOC"), "{problem}");
}

#[tokio::test]
async fn without_a_client_nothing_listens() {
    let mut t = without_client().await;
    let (code, why) = t.rig.err("calendar.sign_in", json!({})).await;
    assert_eq!(code, -32001, "{why}");
    assert!(t.card().await.get("sign_in").is_none());
}

#[tokio::test]
async fn the_account_is_named_by_its_primary_calendar() {
    let mut t = ready().await;
    // An id that is no address: the calendar's name.
    t.list.lock().unwrap().pages = vec![json!({"items": [entry("c_1234", "Dana at work", true)]})];
    let s = t.begin().await;
    t.agree(&s, WORK).await;
    assert_eq!(t.card().await["accounts"][0]["account"], "Dana at work");
}

#[tokio::test]
async fn without_a_primary_calendar_nothing_is_saved() {
    let mut t = ready().await;
    t.list.lock().unwrap().pages = vec![json!({"items": [entry(DANA, "Dana", false)]})];
    let s = t.begin().await;
    let answer = t.agree(&s, DANA).await;
    assert!(page_of(&answer).starts_with("Switchyard is not connected."));
    assert_eq!(
        t.problem().await,
        "Google named no main calendar for this account, so nothing was saved."
    );
    t.nothing_saved().await;
}

#[tokio::test]
async fn a_list_that_was_not_read_saves_nothing() {
    let mut t = ready().await;
    let cases = [
        (
            json!({"errors": [{"domain": "usageLimits", "reason": "accessNotConfigured"}]}),
            "Switch on the Google Calendar API in your Google project, then sign in again.",
        ),
        (
            json!({"errors": [{"reason": "domainPolicy"}], "message": "Blocked by the domain."}),
            "Blocked by the domain. Your administrator must allow this app.",
        ),
        (
            json!({"errors": [{"reason": "rateLimitExceeded"}]}),
            TRY_AGAIN_LATER,
        ),
    ];
    for (error, sentence) in cases {
        t.list.lock().unwrap().failure = Some((403, json!({"error": error})));
        let s = t.begin().await;
        t.agree(&s, DANA).await;
        assert_eq!(t.problem().await, sentence);
        t.nothing_saved().await;
    }
    // A page that cannot be read, also the second.
    t.list.lock().unwrap().failure = None;
    t.list.lock().unwrap().pages = vec![
        json!({"items": [entry(DANA, "Dana", true)], "nextPageToken": "page-1"}),
        json!({"items": "none"}),
    ];
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    assert_eq!(
        t.problem().await,
        "Google's list of calendars cannot be read. Try again."
    );
    // A list without an end.
    t.list.lock().unwrap().pages = vec![
        json!({"items": [entry(DANA, "Dana", true)], "nextPageToken": "page-1"}),
        json!({"items": [], "nextPageToken": "page-1"}),
    ];
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    assert_eq!(
        t.problem().await,
        "Google's list of calendars cannot be read. Try again."
    );
    t.nothing_saved().await;
}

#[tokio::test]
async fn a_wrong_state_is_refused_and_the_sign_in_goes_on() {
    let mut t = ready().await;
    let s = t.begin().await;
    let code = t.code(&s, DANA);
    for target in [
        format!("/callback?state=wrong&code={code}"),
        format!("/callback?code={code}"),
        "/callback?state=wrong&error=access_denied".to_string(),
        format!("/callback?state={}x&code={code}", s.state),
        format!("/other?state={}&code={code}", s.state),
        format!("/callback?state={}", s.state),
    ] {
        assert_not_found(&get(s.port, &target).await);
    }
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    assert!(t.exchanges().is_empty(), "the code went to nobody");
    let answer = get(s.port, &format!("/callback?state={}&code={code}", s.state)).await;
    assert!(answer.contains("is connected"), "{answer}");
}

#[tokio::test]
async fn a_favicon_and_a_post_do_not_end_it() {
    let mut t = ready().await;
    let s = t.begin().await;
    assert_not_found(&get(s.port, "/favicon.ico").await);
    let post = format!(
        "POST /callback?state={}&code=x HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
        s.state
    );
    assert_not_found(&send(s.port, &post).await);
    assert_not_found(&send(s.port, "nonsense\r\n\r\n").await);
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    assert!(t.agree(&s, DANA).await.contains("is connected"));
}

#[tokio::test]
async fn a_second_callback_finds_nothing() {
    let t = ready().await;
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    assert!(connect(s.port).await.is_err(), "the port is still open");
    assert_eq!(t.exchanges().len(), 1);
}

#[tokio::test]
async fn one_permission_only_saves_nothing() {
    let mut t = ready().await;
    for granted in [EVENTS_SCOPE, LIST_SCOPE] {
        t.stand.google.grant(&[granted]);
        let s = t.begin().await;
        t.agree(&s, DANA).await;
        assert_eq!(
            t.problem().await,
            "Switchyard needs both permissions: to see your calendars and to see their events."
        );
        t.nothing_saved().await;
    }
    assert!(t.list.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn no_at_google_saves_nothing() {
    let mut t = ready().await;
    for (error, sentence) in [
        ("access_denied", "Sign-in was cancelled."),
        (
            "%3Cb%3Eyour+words",
            "Google did not finish the sign-in. Try again.",
        ),
    ] {
        let s = t.begin().await;
        let target = format!("/callback?state={}&error={error}", s.state);
        let answer = get(s.port, &target).await;
        assert!(!answer.contains("words"), "{answer}");
        assert_eq!(t.problem().await, sentence);
        closed(s.port).await;
        t.nothing_saved().await;
    }
    assert!(t.exchanges().is_empty());
}

#[tokio::test]
async fn closing_the_connection_cancels() {
    let mut t = ready().await;
    let s = t.begin().await;
    drop(s.app);
    closed(s.port).await;
    for _ in 0..20 {
        if t.card().await.get("sign_in").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let card = t.card().await;
    assert!(card.get("sign_in").is_none(), "{card}");
    t.nothing_saved().await;
}

#[tokio::test]
async fn five_minutes_without_the_browser() {
    let mut t = ready().await;
    let s = t.begin().await;
    t.pass(240);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    t.pass(61);
    assert_eq!(t.problem().await, "Sign-in was not finished.");
    closed(s.port).await;
    t.nothing_saved().await;
    // The failure is told for ten minutes.
    t.pass(540);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(t.card().await["sign_in"]["state"], "failed");
    t.pass(61);
    for _ in 0..40 {
        if t.card().await.get("sign_in").is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("still told: {}", t.card().await);
}

#[tokio::test]
async fn a_second_sign_in_replaces_the_first() {
    let mut t = ready().await;
    let first = t.begin().await;
    let second = t.begin().await;
    closed(first.port).await;
    assert_ne!(first.state, second.state);
    // The end of the first one's connection is nothing to the second.
    drop(first.app);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    assert!(t.agree(&second, DANA).await.contains("is connected"));
}

#[tokio::test]
async fn a_core_that_stops_closes_the_port() {
    let mut t = ready().await;
    let s = t.begin().await;
    t.rig.stop_core().await;
    closed(s.port).await;
}

#[tokio::test]
async fn google_refuses_the_code_or_cannot_be_reached() {
    let mut t = ready().await;
    let cases = [
        (
            (400, "invalid_grant"),
            "Google did not accept the sign-in. Try again.",
        ),
        (
            (401, "invalid_client"),
            "Google does not accept the client ID and secret. Change the client.",
        ),
        ((429, "slow_down"), TRY_AGAIN_LATER),
        ((503, "backend_error"), TRY_AGAIN_LATER),
    ];
    for (failure, sentence) in cases {
        t.stand.google.fail_with(Some(failure));
        let s = t.begin().await;
        t.agree(&s, DANA).await;
        assert_eq!(t.problem().await, sentence);
        t.nothing_saved().await;
    }
    t.stand
        .google
        .fail_saying(400, "admin_policy_enforced", "Not allowed here.");
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    let problem = t.problem().await;
    assert!(problem.starts_with("Not allowed here."), "{problem}");
    assert!(
        problem.ends_with(" Your administrator must allow this app."),
        "{problem}"
    );
    // The refusal repeated what was sent.
    assert!(!problem.contains("code-marker"), "{problem}");
    assert!(!problem.contains(CLIENT_SECRET), "{problem}");
    let verifier = t.exchanges().last().unwrap()["code_verifier"].clone();
    assert!(!problem.contains(&verifier), "{problem}");
    t.nothing_saved().await;

    t.stand.google.fail_with(None);
    t.stand.google.unreachable(true);
    let s = t.begin().await;
    t.agree(&s, DANA).await;
    assert_eq!(t.problem().await, "Google cannot be reached.");
    t.nothing_saved().await;
    // The next sign-in takes the failure away.
    t.stand.google.unreachable(false);
    let _s = t.begin().await;
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
}

#[tokio::test]
async fn the_listener_is_on_loopback_only() {
    let t = ready().await;
    let s = t.begin().await;
    // A listener on every address would answer these too.
    for other in ["127.0.0.2", "::1"] {
        let tried =
            tokio::time::timeout(Duration::from_secs(2), TcpStream::connect((other, s.port))).await;
        assert!(!matches!(tried, Ok(Ok(_))), "{other} is answered");
    }
    #[cfg(target_os = "linux")]
    {
        let sockets = std::fs::read_to_string("/proc/net/tcp").unwrap();
        let listening: Vec<&str> = sockets
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace().skip(1);
                let (local, state) = (fields.next()?, fields.nth(1)?);
                let (address, port) = local.split_once(':')?;
                (state == "0A" && u16::from_str_radix(port, 16) == Ok(s.port)).then_some(address)
            })
            .collect();
        assert_eq!(listening, ["0100007F"]);
    }
}

#[tokio::test]
async fn a_slow_or_endless_request_is_dropped() {
    let mut t = ready().await;
    let s = t.begin().await;
    // Longer than 64 KB, with the right state.
    let mut endless = connect(s.port).await.unwrap();
    let request = format!(
        "GET /callback?state={}&code=x HTTP/1.1\r\nX: {}",
        s.state,
        "x".repeat(70_000)
    );
    let _ = endless.write_all(request.as_bytes()).await;
    let started = std::time::Instant::now();
    assert_eq!(answer_of(&mut endless).await, "");
    assert!(started.elapsed() < Duration::from_secs(4), "not by length");
    // Four that never end their request: a fifth waits until they are dropped.
    let mut slow = Vec::new();
    for _ in 0..4 {
        let mut stream = connect(s.port).await.unwrap();
        stream.write_all(b"GET /callback").await.unwrap();
        slow.push(stream);
    }
    let started = std::time::Instant::now();
    assert_not_found(&get(s.port, "/favicon.ico").await);
    assert!(started.elapsed() > Duration::from_secs(3), "five at once");
    for mut stream in slow {
        assert_eq!(answer_of(&mut stream).await, "");
    }
    assert_eq!(t.card().await["sign_in"], json!({"state": "waiting"}));
    assert!(t.agree(&s, DANA).await.contains("is connected"));
}

#[tokio::test]
async fn a_browser_with_many_cookies_is_read() {
    let t = ready().await;
    let s = t.begin().await;
    let request = format!(
        "GET /callback?state={}&code={} HTTP/1.1\r\nCookie: a={}\r\n\r\n",
        s.state,
        t.code(&s, DANA),
        "x".repeat(30_000)
    );
    let answer = send(s.port, &request).await;
    assert!(answer.contains("is connected"), "{answer}");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn files_under(dir: &std::path::Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        match entry.file_type().unwrap() {
            kind if kind.is_dir() => text.push_str(&files_under(&entry.path())),
            kind if kind.is_file() => {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                text.push_str(&String::from_utf8_lossy(&bytes));
            }
            _ => {}
        }
    }
    text
}

#[tokio::test]
async fn no_code_token_or_secret_is_in_a_log_an_event_or_an_answer() {
    let log = Log::default();
    let sink = log.clone();
    // For every thread, the blocking ones too; so it also has what the other tests log.
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish(),
    )
    .expect("only this test sets one");
    let mut t = ready().await;
    let mut watcher = Client::connect(&t.rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    let mut shown = String::new();
    let mut states = Vec::new();
    for failure in [None, Some((400, "invalid_grant"))] {
        t.stand.google.fail_with(failure);
        let s = t.begin().await;
        states.push(s.state.clone());
        // What the app gets: the address, which has the challenge and the state.
        shown.push_str(&s.url.replace(&s.state, ""));
        shown.push_str(&t.card().await.to_string());
        shown.push_str(&t.agree(&s, DANA).await);
        shown.push_str(&t.card().await.to_string());
    }
    let wait = Duration::from_millis(300);
    while let Ok(Some(line)) = tokio::time::timeout(wait, watcher.recv_forever()).await {
        shown.push_str(&line.to_string());
    }
    shown.push_str(&files_under(&t.rig.cfg.data_dir));
    tracing::info!("the log works");
    tokio::task::spawn_blocking(|| tracing::info!("also on a blocking thread"))
        .await
        .unwrap();
    let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(log.contains("the log works") && log.contains("also on a blocking thread"));
    let mut secrets = vec![
        "code-marker".to_string(),
        "access-marker".to_string(),
        "refresh-marker".to_string(),
        CLIENT_SECRET.to_string(),
    ];
    let exchanges = t.exchanges();
    secrets.extend(exchanges.iter().map(|f| f["code_verifier"].clone()));
    for secret in &secrets {
        assert!(!shown.contains(secret), "{secret} is shown: {shown}");
        assert!(!log.contains(secret), "{secret} is in the log: {log}");
    }
    for state in &states {
        assert!(!log.contains(state), "the state is in the log: {log}");
        assert!(!shown.contains(state), "the state is shown: {shown}");
    }
}
