//! The owner's OAuth client, the accounts and their tokens, against stand-ins of Google's token
//! address and of the key store.

mod common;
#[path = "common/google.rs"]
mod google;

use common::direct::{until, Rig};
use common::Client;
use google::{rig_with, Stand, CLIENT, CLIENT_SECRET};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::{CalendarError, Engine, LoginEnd};
use switchyard_secrets::{calendar_key, Secret, CALENDAR_CLIENT_KEY};

const DANA: &str = "dana@example.com";
const WORK: &str = "dana@work.example";
const TESTING: &str =
    "Your Google project is in Testing, so logins end after 7 days. Set it to In production.";

/// A Core without the loop of the calendar: these tests count what is asked of Google.
async fn rig() -> (Rig, Stand) {
    let no_loop = |cfg: &mut CoreConfig| cfg.calendar_round_every = Some(Duration::MAX);
    rig_with(no_loop, |_| None).await
}

fn engine(rig: &Rig) -> Arc<Engine> {
    rig.core.as_ref().unwrap().engine.clone()
}

fn days(rig: &Rig, days: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(days * 86_400, Ordering::SeqCst);
}

async fn set_client(rig: &mut Rig) -> Value {
    let params = json!({"client_id": CLIENT, "secret": CLIENT_SECRET});
    rig.ok("calendar.set_client", params).await
}

/// A login of `account` as a sign-in would leave it; gives its refresh token.
async fn sign_in(rig: &Rig, stand: &Stand, account: &str) -> String {
    let refresh = stand.google.refresh_token(CLIENT, account);
    add(rig, account, CLIENT, &refresh).await.unwrap();
    refresh
}

/// What the sign-in does with the tokens of a code that `client` exchanged.
async fn add(rig: &Rig, account: &str, client: &str, refresh: &str) -> Result<(), CalendarError> {
    let refresh = Secret::new(refresh.to_string());
    engine(rig)
        .calendar_add_account(account, client, refresh)
        .await
}

/// Ends the login that is there now.
async fn ended(rig: &Rig, account: &str, why: LoginEnd) {
    let engine = engine(rig);
    let login = engine.calendar_login(account).unwrap();
    engine.calendar_login_ended(account, login, why).await;
}

async fn accounts(rig: &mut Rig) -> Value {
    rig.ok("calendar.accounts", Value::Null).await
}

fn file_text(rig: &Rig) -> String {
    std::fs::read_to_string(rig.cfg.data_dir.join("calendar.json")).unwrap_or_default()
}

async fn watcher(rig: &Rig) -> Client {
    let mut watcher = Client::connect(&rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    watcher
}

/// Every event that came until none came for a while.
async fn events(watcher: &mut Client) -> Vec<Value> {
    let mut seen = Vec::new();
    let wait = Duration::from_millis(300);
    while let Ok(Some(line)) = tokio::time::timeout(wait, watcher.recv_forever()).await {
        seen.push(line["params"].clone());
    }
    seen
}

fn notices(events: &[Value]) -> Vec<Value> {
    events
        .iter()
        .filter(|e| e["type"] == "notice")
        .map(|e| e["data"].clone())
        .collect()
}

fn changes(events: &[Value]) -> usize {
    events
        .iter()
        .filter(|e| e["type"] == "calendar_changed")
        .count()
}

async fn expired(rig: &Rig, account: &str) {
    assert_eq!(
        engine(rig).calendar_access_token(account).await.err(),
        Some(CalendarError::Expired)
    );
}

#[tokio::test]
async fn a_client_is_saved_with_its_secret_in_the_key_store() {
    let (mut rig, stand) = rig().await;
    let before = accounts(&mut rig).await;
    assert_eq!(before, json!({"accounts": []}));
    let mut watcher = watcher(&rig).await;
    let answer = set_client(&mut rig).await;
    assert_eq!(answer, json!({"client_id": CLIENT, "accounts": []}));
    assert_eq!(accounts(&mut rig).await, answer);
    assert_eq!(changes(&events(&mut watcher).await), 1);
    assert_eq!(
        stand.keychain.value(CALENDAR_CLIENT_KEY).as_deref(),
        Some(CLIENT_SECRET)
    );
    let file = file_text(&rig);
    assert!(file.contains(CLIENT), "{file}");
    assert!(!file.contains(CLIENT_SECRET), "{file}");
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(rig.cfg.data_dir.join("calendar.json")).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(stand.google.requests(), 0, "nothing is asked");
}

#[tokio::test]
async fn a_client_without_a_secret_asks_without_one() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    // Saved again without one: the old secret is gone.
    stand.google.client(CLIENT, None);
    rig.ok("calendar.set_client", json!({"client_id": CLIENT}))
        .await;
    assert_eq!(stand.keychain.value(CALENDAR_CLIENT_KEY), None);
    sign_in(&rig, &stand, DANA).await;
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    assert!(!stand.google.forms()[0].contains_key("client_secret"));
    // An empty one is none.
    rig.ok(
        "calendar.set_client",
        json!({"client_id": CLIENT, "secret": ""}),
    )
    .await;
    assert_eq!(stand.keychain.value(CALENDAR_CLIENT_KEY), None);
}

#[tokio::test]
async fn an_access_token_is_asked_once_and_kept_in_memory() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let refresh = sign_in(&rig, &stand, DANA).await;
    assert_eq!(stand.google.requests(), 0);
    let engine = engine(&rig);
    let (first, second) = tokio::join!(
        engine.calendar_access_token(DANA),
        engine.calendar_access_token(DANA)
    );
    let access = first.unwrap().expose().to_string();
    assert_eq!(second.unwrap().expose(), access);
    assert_eq!(
        engine.calendar_access_token(DANA).await.unwrap().expose(),
        access
    );
    assert_eq!(stand.google.requests(), 1);
    let form = &stand.google.forms()[0];
    assert_eq!(form["refresh_token"], refresh);
    assert_eq!(form["client_secret"], CLIENT_SECRET);
    assert!(!file_text(&rig).contains(&access));
    let key = calendar_key(DANA);
    assert_eq!(
        stand.keychain.value(&key).as_deref(),
        Some(refresh.as_str())
    );
    let mut entries = vec![CALENDAR_CLIENT_KEY.to_string(), key];
    entries.sort();
    assert_eq!(stand.keychain.calendar_entries(), entries);
    // About to end: less than a minute of its 3599 seconds is left.
    rig.cfg.clock_ahead.fetch_add(3550, Ordering::SeqCst);
    let new = engine.calendar_access_token(DANA).await.unwrap();
    assert_ne!(new.expose(), access);
    assert_eq!(stand.google.requests(), 2);
}

#[tokio::test]
async fn what_google_answers_is_told_apart() {
    let (mut rig, stand) = rig().await;
    let engine = engine(&rig);
    let ask = || engine.calendar_access_token(DANA);
    assert_eq!(ask().await.err(), Some(CalendarError::NoClient));
    assert_eq!(
        add(&rig, DANA, CLIENT, "refresh-marker").await,
        Err(CalendarError::NoClient)
    );
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    stand.google.fail_with(Some((429, "rate_limit_exceeded")));
    assert_eq!(ask().await.err(), Some(CalendarError::Limited));
    stand.google.fail_with(Some((503, "backend_error")));
    assert!(matches!(ask().await, Err(CalendarError::Unreachable(_))));
    stand.google.fail_with(Some((401, "invalid_client")));
    assert!(matches!(ask().await, Err(CalendarError::Refused(_))));
    stand.google.fail_with(None);
    ask().await.unwrap();
    // None of this ended the login.
    assert_eq!(
        accounts(&mut rig).await["accounts"][0]["state"],
        "connected"
    );
}

#[tokio::test]
async fn a_login_that_ended_is_told_once() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let refresh = sign_in(&rig, &stand, DANA).await;
    days(&rig, 30);
    let mut watcher = watcher(&rig).await;
    stand.google.end(&refresh);
    expired(&rig, DANA).await;
    assert!(engine(&rig).calendar_access_token(DANA).await.is_err());
    ended(&rig, DANA, LoginEnd::Expired).await;
    let seen = events(&mut watcher).await;
    let told = notices(&seen);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["kind"], "connector_refused");
    assert_eq!(told[0]["connector"], "calendar");
    assert_eq!(told[0]["title"], "A Google login has expired");
    assert_eq!(told[0]["body"], format!("Sign in again. {DANA}"));
    assert_eq!(told[0]["session_id"], Value::Null);
    assert_eq!(changes(&seen), 1);
    let account = accounts(&mut rig).await["accounts"][0].clone();
    assert_eq!(account["state"], "refused");
    assert_eq!(
        account["problem"],
        "A Google login has expired. Sign in again."
    );

    // Not again after a restart either.
    rig.stop_core().await;
    rig.start_core().await;
    let mut watcher = self::watcher(&rig).await;
    ended(&rig, DANA, LoginEnd::Expired).await;
    assert!(notices(&events(&mut watcher).await).is_empty());
    assert_eq!(accounts(&mut rig).await["accounts"][0]["state"], "refused");

    // A new sign-in that works, then it ends again.
    let refresh = sign_in(&rig, &stand, DANA).await;
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    assert_eq!(
        accounts(&mut rig).await["accounts"][0]["state"],
        "connected"
    );
    days(&rig, 30);
    stand.google.end(&refresh);
    expired(&rig, DANA).await;
    assert_eq!(notices(&events(&mut watcher).await).len(), 1);
}

#[tokio::test]
async fn a_young_login_that_ends_names_testing() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let young = sign_in(&rig, &stand, DANA).await;
    let other = sign_in(&rig, &stand, WORK).await;
    days(&rig, 6);
    let mut watcher = watcher(&rig).await;
    stand.google.end(&young);
    expired(&rig, DANA).await;
    let told = notices(&events(&mut watcher).await);
    assert_eq!(told[0]["body"], TESTING);
    // Said once for a client.
    stand.google.end(&other);
    expired(&rig, WORK).await;
    let told = notices(&events(&mut watcher).await);
    assert_eq!(told[0]["body"], format!("Sign in again. {WORK}"));
    // An old one does not name it, also for a client that was never told.
    stand
        .google
        .client("2-new.apps.googleusercontent.com", None);
    rig.ok(
        "calendar.set_client",
        json!({"client_id": "2-new.apps.googleusercontent.com"}),
    )
    .await;
    let refresh = stand
        .google
        .refresh_token("2-new.apps.googleusercontent.com", DANA);
    add(&rig, DANA, "2-new.apps.googleusercontent.com", &refresh)
        .await
        .unwrap();
    days(&rig, 30);
    events(&mut watcher).await;
    stand.google.end(&refresh);
    expired(&rig, DANA).await;
    let told = notices(&events(&mut watcher).await);
    assert_eq!(told[0]["body"], format!("Sign in again. {DANA}"));
}

#[tokio::test]
async fn an_admin_who_blocks_is_said_with_googles_sentence() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, WORK).await;
    let mut watcher = watcher(&rig).await;
    let why = LoginEnd::Blocked("Access blocked by your administrator.".into());
    ended(&rig, WORK, why).await;
    let account = accounts(&mut rig).await["accounts"][0].clone();
    assert_eq!(account["state"], "refused");
    assert_eq!(
        account["problem"],
        "Access blocked by your administrator. Your administrator must allow this app."
    );
    let told = notices(&events(&mut watcher).await);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["connector"], "calendar");
    assert_eq!(told[0]["title"], "A Google account is blocked");
}

#[tokio::test]
async fn another_client_refuses_the_accounts_that_are_there() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    // The same client again changes nothing of them.
    set_client(&mut rig).await;
    assert_eq!(
        accounts(&mut rig).await["accounts"][0]["state"],
        "connected"
    );
    let answer = rig
        .ok(
            "calendar.set_client",
            json!({"client_id": "2-new.apps.googleusercontent.com"}),
        )
        .await;
    let account = &answer["accounts"][0];
    assert_eq!(account["state"], "refused");
    assert_eq!(account["problem"], "Sign in again: the client changed.");
    let mut watcher = watcher(&rig).await;
    let asked = stand.google.requests();
    assert!(engine(&rig).calendar_access_token(DANA).await.is_err());
    assert_eq!(stand.google.requests(), asked, "the old login is not sent");
    assert!(notices(&events(&mut watcher).await).is_empty());
}

#[tokio::test]
async fn the_same_account_twice_is_one_entry_with_the_new_token() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    let first = engine(&rig).calendar_access_token(DANA).await.unwrap();
    let mut watcher = watcher(&rig).await;
    let second = sign_in(&rig, &stand, DANA).await;
    assert_eq!(changes(&events(&mut watcher).await), 1);
    let list = accounts(&mut rig).await["accounts"].clone();
    assert_eq!(
        list,
        json!([{"account": DANA, "state": "connected", "calendars": []}])
    );
    assert_eq!(
        stand.keychain.value(&calendar_key(DANA)).as_deref(),
        Some(second.as_str())
    );
    let new = engine(&rig).calendar_access_token(DANA).await.unwrap();
    assert_ne!(new.expose(), first.expose());
    assert_eq!(
        stand.google.forms().last().unwrap()["refresh_token"],
        second
    );
}

async fn choose(rig: &mut Rig) {
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["calendar"]["calendars"] = json!([
        {"account": DANA, "id": "team@group.calendar.google.com", "on": true},
        {"account": WORK, "id": WORK, "on": false},
    ]);
    let params = json!({"settings": settings, "keys": ["calendar"]});
    rig.ok("settings.save", params).await;
}

async fn choices(rig: &mut Rig) -> Value {
    rig.ok("settings.get", Value::Null).await["calendar"]["calendars"].clone()
}

#[tokio::test]
async fn removing_an_account_removes_its_token_and_its_choices() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    sign_in(&rig, &stand, WORK).await;
    choose(&mut rig).await;
    let mut watcher = watcher(&rig).await;
    let answer = rig
        .ok("calendar.remove_account", json!({"account": DANA}))
        .await;
    assert_eq!(answer["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(answer["accounts"][0]["account"], WORK);
    assert_eq!(changes(&events(&mut watcher).await), 1);
    assert_eq!(stand.keychain.value(&calendar_key(DANA)), None);
    assert!(stand.keychain.value(&calendar_key(WORK)).is_some());
    assert!(!file_text(&rig).contains(DANA));
    assert_eq!(
        choices(&mut rig).await,
        json!([{"account": WORK, "id": WORK, "on": false}])
    );
    let (code, why) = rig
        .err("calendar.remove_account", json!({"account": DANA}))
        .await;
    assert_eq!((code, why.as_str()), (-32001, "account not found"));
}

#[tokio::test]
async fn disconnecting_removes_everything() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    sign_in(&rig, &stand, WORK).await;
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    choose(&mut rig).await;
    assert_eq!(stand.keychain.calendar_entries().len(), 3);
    let answer = rig
        .ok("calendar.set_client", json!({"client_id": ""}))
        .await;
    assert_eq!(answer, json!({"accounts": []}));
    assert_eq!(stand.keychain.calendar_entries(), Vec::<String>::new());
    assert!(!file_text(&rig).contains(DANA));
    assert_eq!(choices(&mut rig).await, json!([]));
    assert_eq!(
        engine(&rig).calendar_access_token(DANA).await.err(),
        Some(CalendarError::NoClient)
    );
}

#[tokio::test]
async fn a_key_store_that_cannot_be_read_is_said_and_holds_nothing() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    let mut watcher = watcher(&rig).await;
    stand.keychain.broken.store(true, Ordering::SeqCst);
    assert!(matches!(
        engine(&rig).calendar_access_token(DANA).await,
        Err(CalendarError::KeyStore(_))
    ));
    let account = accounts(&mut rig).await["accounts"][0].clone();
    assert_eq!(account["state"], "unreachable");
    assert_eq!(account["problem"], "The key store cannot be read.");
    let seen = events(&mut watcher).await;
    assert_eq!(changes(&seen), 1);
    assert!(notices(&seen).is_empty());
    assert_eq!(rig.ok("hold.get", Value::Null).await["on"], false);
    assert_eq!(stand.google.requests(), 0);
    // Nothing is saved or removed while it cannot be written.
    for (method, params) in [
        ("calendar.set_client", json!({"client_id": CLIENT})),
        ("calendar.set_client", json!({"client_id": ""})),
        ("calendar.remove_account", json!({"account": DANA})),
    ] {
        assert_eq!(rig.err(method, params).await.0, -32004, "{method}");
    }
    assert!(matches!(
        add(&rig, WORK, CLIENT, "refresh-marker").await,
        Err(CalendarError::KeyStore(_))
    ));
    assert_eq!(
        accounts(&mut rig).await["accounts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    stand.keychain.broken.store(false, Ordering::SeqCst);
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    assert_eq!(
        accounts(&mut rig).await["accounts"][0]["state"],
        "connected"
    );
}

const BAD_CLIENT: &str = "Google does not accept the client ID and secret. Change the client.";

async fn first_account(rig: &mut Rig) -> Value {
    accounts(rig).await["accounts"][0].clone()
}

/// A save of `calendar.json` fails while this folder is where its new text goes.
fn block_the_file(rig: &Rig) -> std::path::PathBuf {
    let folder = rig.cfg.data_dir.join("calendar.json.new");
    std::fs::create_dir(&folder).unwrap();
    folder
}

#[tokio::test]
async fn a_client_google_does_not_accept_is_said_until_it_works() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    let file = file_text(&rig);
    stand.google.client(CLIENT, Some("another-secret"));
    let mut watcher = watcher(&rig).await;
    assert_eq!(
        engine(&rig).calendar_access_token(DANA).await.err(),
        Some(CalendarError::Refused(BAD_CLIENT.into()))
    );
    let account = first_account(&mut rig).await;
    assert_eq!(account["state"], "unreachable");
    assert_eq!(account["problem"], BAD_CLIENT);
    let seen = events(&mut watcher).await;
    assert!(notices(&seen).is_empty());
    assert_eq!(changes(&seen), 1);
    assert_eq!(file_text(&rig), file, "nothing is stored");
    // Cleared by a refresh that works.
    stand.google.client(CLIENT, Some(CLIENT_SECRET));
    engine(&rig).calendar_access_token(DANA).await.unwrap();
    assert_eq!(first_account(&mut rig).await["state"], "connected");
    // And by saving a client, also the same one.
    stand.google.client(CLIENT, Some("another-secret"));
    set_client(&mut rig).await;
    assert!(engine(&rig).calendar_access_token(DANA).await.is_err());
    assert_eq!(first_account(&mut rig).await["state"], "unreachable");
    set_client(&mut rig).await;
    let account = first_account(&mut rig).await;
    assert_eq!(account["state"], "connected");
    assert_eq!(account.get("problem"), None);
}

#[tokio::test]
async fn google_that_cannot_be_reached_ends_nothing() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    stand.google.unreachable(true);
    assert_eq!(
        engine(&rig).calendar_access_token(DANA).await.err(),
        Some(CalendarError::Unreachable(
            "Google cannot be reached.".into()
        ))
    );
    assert_eq!(first_account(&mut rig).await["state"], "connected");
    stand.google.unreachable(false);
    engine(&rig).calendar_access_token(DANA).await.unwrap();
}

#[tokio::test]
async fn an_admins_block_at_the_token_address_needs_the_owner() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let refresh = sign_in(&rig, &stand, WORK).await;
    let mut watcher = watcher(&rig).await;
    let says = "Access blocked by your administrator.";
    stand.google.fail_saying(400, "admin_policy_enforced", says);
    let asked = engine(&rig).calendar_access_token(WORK).await;
    assert!(matches!(asked, Err(CalendarError::Refused(_))), "{asked:?}");
    let account = first_account(&mut rig).await;
    assert_eq!(account["state"], "refused");
    let problem = account["problem"].as_str().unwrap();
    assert!(problem.starts_with(says), "{problem}");
    assert!(
        problem.ends_with("Your administrator must allow this app."),
        "{problem}"
    );
    let seen = events(&mut watcher).await;
    let told = notices(&seen);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["title"], "A Google account is blocked");
    // Google's answer repeated what was sent; none of it is shown on.
    let mut shown: Vec<String> = seen.iter().map(Value::to_string).collect();
    shown.extend([account.to_string(), file_text(&rig), format!("{asked:?}")]);
    for text in shown {
        assert!(!text.contains(&refresh), "{text}");
        assert!(!text.contains(CLIENT_SECRET), "{text}");
    }
}

#[tokio::test]
async fn an_answer_for_an_earlier_login_does_not_end_the_new_one() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let old = sign_in(&rig, &stand, DANA).await;
    let earlier = engine(&rig).calendar_login(DANA).unwrap();
    days(&rig, 30);
    let mut watcher = watcher(&rig).await;
    stand.google.end(&old);
    stand.google.hold();
    let asking = engine(&rig);
    let asking = tokio::spawn(async move { asking.calendar_access_token(DANA).await });
    until("Google was asked", || stand.google.held() == 1).await;
    sign_in(&rig, &stand, DANA).await;
    stand.google.release();
    assert!(asking.await.unwrap().is_err());
    // The same for an answer of the calendar that names the earlier login.
    engine(&rig)
        .calendar_login_ended(DANA, earlier, LoginEnd::Expired)
        .await;
    assert!(notices(&events(&mut watcher).await).is_empty());
    assert_eq!(first_account(&mut rig).await["state"], "connected");
    engine(&rig).calendar_access_token(DANA).await.unwrap();
}

#[tokio::test]
async fn a_refresh_for_what_is_gone_gives_no_token() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    for gone in [
        ("calendar.remove_account", json!({"account": DANA})),
        (
            "calendar.set_client",
            json!({"client_id": "2-new.apps.googleusercontent.com"}),
        ),
    ] {
        set_client(&mut rig).await;
        sign_in(&rig, &stand, DANA).await;
        stand.google.hold();
        let asking = engine(&rig);
        let asking = tokio::spawn(async move { asking.calendar_access_token(DANA).await });
        until("Google was asked", || stand.google.held() == 1).await;
        rig.ok(gone.0, gone.1).await;
        stand.google.release();
        let answer = asking.await.unwrap();
        assert_eq!(answer.err(), Some(CalendarError::Expired), "{}", gone.0);
    }
}

#[tokio::test]
async fn a_login_of_another_client_is_not_saved() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let answer = add(
        &rig,
        DANA,
        "2-new.apps.googleusercontent.com",
        "refresh-marker",
    )
    .await;
    assert_eq!(
        answer,
        Err(CalendarError::Refused(
            "Sign in again: the client changed.".into()
        ))
    );
    assert_eq!(accounts(&mut rig).await["accounts"], json!([]));
    assert_eq!(stand.keychain.calendar_entries(), [CALENDAR_CLIENT_KEY]);
}

#[tokio::test]
async fn a_new_account_that_cannot_be_saved_leaves_no_token() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    block_the_file(&rig);
    assert!(add(&rig, DANA, CLIENT, "refresh-marker").await.is_err());
    assert_eq!(stand.keychain.calendar_entries(), [CALENDAR_CLIENT_KEY]);
}

#[tokio::test]
async fn an_end_that_cannot_be_saved_is_still_told_once() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let refresh = sign_in(&rig, &stand, DANA).await;
    days(&rig, 30);
    let mut watcher = watcher(&rig).await;
    block_the_file(&rig);
    stand.google.end(&refresh);
    expired(&rig, DANA).await;
    expired(&rig, DANA).await;
    assert_eq!(notices(&events(&mut watcher).await).len(), 1);
    assert_eq!(first_account(&mut rig).await["state"], "refused");
}

#[tokio::test]
async fn a_missing_token_does_not_name_testing() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    stand.keychain.forget(&calendar_key(DANA));
    let mut watcher = watcher(&rig).await;
    expired(&rig, DANA).await;
    let told = notices(&events(&mut watcher).await);
    assert_eq!(told[0]["body"], format!("Sign in again. {DANA}"));
    assert_eq!(stand.google.requests(), 0);
}

#[tokio::test]
async fn a_disconnect_that_takes_too_long_is_still_told() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    let mut watcher = watcher(&rig).await;
    // Longer than the 800 ms the key store is waited for.
    *stand.keychain.slow_delete.lock().unwrap() = Some(Duration::from_millis(1500));
    let (code, _) = rig
        .err("calendar.set_client", json!({"client_id": ""}))
        .await;
    assert_eq!(code, -32004);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(changes(&events(&mut watcher).await), 1);
    assert_eq!(accounts(&mut rig).await, json!({"accounts": []}));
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

/// Every file of the data folder, as text.
fn files(dir: &std::path::Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.push_str(&files(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            all.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    all
}

#[tokio::test]
async fn no_secret_is_in_a_log_an_event_or_an_answer() {
    let log = Log::default();
    let sink = log.clone();
    // For the whole test program: the key store is used on other threads.
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish(),
    )
    .unwrap();
    let (mut rig, stand) = rig().await;
    let mut watcher = watcher(&rig).await;
    let mut said = Vec::new();
    said.push(set_client(&mut rig).await.to_string());
    let refresh = sign_in(&rig, &stand, DANA).await;
    let access = engine(&rig).calendar_access_token(DANA).await.unwrap();
    said.push(accounts(&mut rig).await.to_string());
    rig.cfg.clock_ahead.fetch_add(3600, Ordering::SeqCst);
    for failure in [(429, "slow"), (401, "invalid_client"), (503, "down")] {
        stand.google.fail_with(Some(failure));
        said.push(format!(
            "{:?}",
            engine(&rig).calendar_access_token(DANA).await
        ));
    }
    stand.google.fail_with(None);
    stand.keychain.broken.store(true, Ordering::SeqCst);
    said.push(format!(
        "{:?}",
        engine(&rig).calendar_access_token(DANA).await
    ));
    let params = json!({"client_id": CLIENT, "secret": CLIENT_SECRET});
    said.push(rig.err("calendar.set_client", params).await.1);
    stand.keychain.broken.store(false, Ordering::SeqCst);
    stand.google.end(&refresh);
    said.push(format!(
        "{:?}",
        engine(&rig).calendar_access_token(DANA).await
    ));
    said.push(accounts(&mut rig).await.to_string());
    // With the client and the account still there.
    let kept = files(&rig.cfg.data_dir);
    assert!(kept.contains(DANA), "the file was read");
    said.push(kept);
    let answer = rig
        .ok("calendar.remove_account", json!({"account": DANA}))
        .await;
    said.push(answer.to_string());
    let answer = rig
        .ok("calendar.set_client", json!({"client_id": ""}))
        .await;
    said.push(answer.to_string());
    let seen = events(&mut watcher).await;
    assert!(!notices(&seen).is_empty());
    said.extend(seen.iter().map(Value::to_string));
    tracing::info!("the log works");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(text.contains("the log works"));
    said.push(text);
    said.push(files(&rig.cfg.data_dir));
    for shown in &said {
        for secret in [CLIENT_SECRET, refresh.as_str(), access.expose()] {
            assert!(!shown.contains(secret), "a secret is in: {shown}");
        }
    }
}

/// Starts Core anew with a folder where `calendar.json` is: every read fails, and not for a
/// missing file.
async fn start_unreadable(rig: &mut Rig) {
    let file = rig.cfg.data_dir.join("calendar.json");
    rig.ok("system.ping", Value::Null).await;
    rig.stop_core().await;
    std::fs::rename(&file, file.with_extension("kept")).unwrap();
    std::fs::create_dir(&file).unwrap();
    rig.start_core().await;
}

fn put_the_file_back(rig: &Rig) {
    let file = rig.cfg.data_dir.join("calendar.json");
    // Not there when something moved it away, which the test then says.
    let _ = std::fs::remove_dir(&file);
    std::fs::rename(file.with_extension("kept"), &file).unwrap();
}

fn broken_files(rig: &Rig) -> Vec<String> {
    std::fs::read_dir(&rig.cfg.data_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("calendar.json.broken"))
        .collect()
}

#[tokio::test]
async fn a_calendar_file_that_cannot_be_read_once_keeps_its_accounts() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    sign_in(&rig, &stand, DANA).await;
    let file = file_text(&rig);
    start_unreadable(&mut rig).await;
    // Not an answer without a client and without accounts.
    let (code, why) = rig.err("calendar.accounts", Value::Null).await;
    assert_eq!(code, -32603, "{why}");
    put_the_file_back(&rig);
    let card = accounts(&mut rig).await;
    assert_eq!(card["client_id"], CLIENT);
    assert_eq!(card["accounts"][0]["account"], DANA);
    assert_eq!(broken_files(&rig), Vec::<String>::new());
    assert_eq!(file_text(&rig), file);
}

#[tokio::test]
async fn a_change_while_the_calendar_file_cannot_be_read_touches_no_key() {
    let (mut rig, stand) = rig().await;
    set_client(&mut rig).await;
    let refresh = sign_in(&rig, &stand, DANA).await;
    start_unreadable(&mut rig).await;
    for (method, params) in [
        (
            "calendar.set_client",
            json!({"client_id": CLIENT, "secret": "another-secret"}),
        ),
        ("calendar.set_client", json!({"client_id": CLIENT})),
        ("calendar.set_client", json!({"client_id": ""})),
        ("calendar.remove_account", json!({"account": DANA})),
    ] {
        let (code, why) = rig.err(method, params.clone()).await;
        assert_eq!(code, -32603, "{method} {params}: {why}");
    }
    assert!(matches!(
        add(&rig, WORK, CLIENT, "refresh-marker").await,
        Err(CalendarError::KeyStore(_))
    ));
    let mut entries = vec![CALENDAR_CLIENT_KEY.to_string(), calendar_key(DANA)];
    entries.sort();
    assert_eq!(stand.keychain.calendar_entries(), entries);
    assert_eq!(
        stand.keychain.value(CALENDAR_CLIENT_KEY).as_deref(),
        Some(CLIENT_SECRET)
    );
    assert_eq!(
        stand.keychain.value(&calendar_key(DANA)).as_deref(),
        Some(refresh.as_str())
    );
    put_the_file_back(&rig);
    let card = accounts(&mut rig).await;
    assert_eq!(card["accounts"].as_array().unwrap().len(), 1, "{card}");
}
