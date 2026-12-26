//! `calendar.sign_in`: Google's loopback flow. Core listens on this computer for the browser that
//! comes back from Google, exchanges the code, reads the list of calendars and saves the account.
//! Neither the request line, the code nor the `state` is logged or shown.

use super::accounts::CalendarFile;
use super::oauth::{self, Pkce, TokenError};
use super::*;
use crate::dispatch::Conn;
use std::net::Ipv4Addr;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use switchyard_intake::calendar::{self, GoogleError};
use switchyard_intake::{HttpRequest, HttpResponse};
use switchyard_proto::{SignInAnswer, SignInStep};
use switchyard_secrets::{Secret, CALENDAR_CLIENT_KEY};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

/// How long the browser is waited for.
const WAIT: chrono::TimeDelta = chrono::TimeDelta::minutes(5);
/// How long a failure is told.
const TOLD: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// How often the clock and the app's connection are looked at.
const LOOK: Duration = Duration::from_millis(250);
/// One connection to the listener: its time, its length and how many at once.
const REQUEST_TIME: Duration = Duration::from_secs(5);
/// Cookies for 127.0.0.1 are shared by all ports, so a browser may send many.
const LONGEST_REQUEST: usize = 64 * 1024;
const REQUESTS_AT_ONCE: usize = 4;
/// Of the list of calendars.
const PAGES: usize = 10;

const NOT_FINISHED: &str = "Sign-in was not finished.";
const CANCELLED: &str = "Sign-in was cancelled.";
const DENIED_OTHERWISE: &str = "Google did not finish the sign-in. Try again.";
const NOT_ACCEPTED: &str = "Google did not accept the sign-in. Try again.";
const BAD_CLIENT: &str = "Google does not accept the client ID and secret. Change the client.";
const UNREACHABLE: &str = "Google cannot be reached.";
const LATER: &str = "Google cannot take the sign-in now. Try again later.";
const BOTH_NEEDED: &str =
    "Switchyard needs both permissions: to see your calendars and to see their events.";
const NO_LASTING_LOGIN: &str = "Google gave no lasting login. Try again.";
const NOT_ENABLED: &str =
    "Switch on the Google Calendar API in your Google project, then sign in again.";
const MUST_ALLOW: &str = "Your administrator must allow this app.";
const NOT_READ: &str = "Google's list of calendars cannot be read. Try again.";
const NO_PRIMARY: &str = "Google named no main calendar for this account, so nothing was saved.";
const NO_KEY_STORE: &str = "The key store cannot be read.";
const NOT_STORED: &str = "The key store cannot be written.";
const CLIENT_CHANGED: &str = "Sign in again: the client changed.";

// What the browser shows: fixed words only.
const PAGE_CONNECTED: &str = "Switchyard is connected. You can close this page.";
const PAGE_CANCELLED: &str = "Sign-in was cancelled. You can close this page.";
const PAGE_FAILED: &str =
    "Switchyard is not connected. Switchyard says why. You can close this page.";

#[derive(Default)]
pub(crate) struct Kept {
    /// The number of the newest sign-in; an older one ends, and writes its state no more.
    newest: watch::Sender<u64>,
}

/// What one sign-in was begun with.
struct Attempt {
    number: u64,
    client_id: String,
    pkce: Pkce,
    state: String,
    redirect: String,
}

/// What the browser brought back.
enum Callback {
    Code(Secret),
    Cancelled,
    Failed,
}

/// What Google gave for a code.
struct Granted {
    account: String,
    refresh: Secret,
    calendars: Vec<CalendarSeen>,
}

impl Engine {
    /// Begins a sign-in and answers the address to open. It goes on by itself until the browser
    /// came back, 5 minutes passed, the app's connection ended, a newer one began or Core stops.
    pub(crate) async fn calendar_sign_in(&self, conn: &Conn) -> ApiResult {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(internal)?;
        let port = listener.local_addr().map_err(internal)?.port();
        // Only the flag: a kept sender would keep the connection open.
        let gone = conn.gone.clone();
        let given_up = Arc::new(AtomicBool::new(false));
        let abandoned = given_up.clone();
        // As one change of the client and the accounts, so that the client cannot be changed or
        // removed between reading it and saying that a sign-in waits.
        let url = self
            .calendar_change(move |engine| {
                // Nobody waits for it any more: it must not replace a newer one.
                if abandoned.load(Ordering::SeqCst) {
                    return Err(rpc(error_code::CONFLICT, "The sign-in was given up."));
                }
                engine.calendar_begin(listener, port, gone)
            })
            .await
            .map_err(|e| {
                given_up.store(true, Ordering::SeqCst);
                rpc(error_code::CREDENTIALS_UNAVAILABLE, e)
            })??;
        to_value(&SignInAnswer { url })
    }

    /// Says that a sign-in waits and leaves it to a task of its own; gives the address to open.
    fn calendar_begin(
        &self,
        listener: TcpListener,
        port: u16,
        gone: Arc<AtomicBool>,
    ) -> Result<String, RpcError> {
        let client_id = CalendarFile::load(&self.cfg.data_dir).client_id;
        if client_id.is_empty() {
            return Err(rpc(error_code::NOT_FOUND, "Add your Google client first."));
        }
        let number = {
            let mut seen = self.calendar.seen.lock().unwrap();
            let newest = &self.calendar.signin.newest;
            newest.send_modify(|n| *n += 1);
            seen.sign_in = Some(SignInState {
                state: SignInStep::Waiting,
                problem: None,
            });
            *newest.borrow()
        };
        self.calendar_changed();
        let attempt = Attempt {
            number,
            client_id,
            pkce: Pkce::new(),
            state: oauth::new_state(),
            redirect: format!("http://127.0.0.1:{port}/callback"),
        };
        let url = oauth::auth_url(
            &self.cfg.google,
            &attempt.client_id,
            &attempt.redirect,
            &attempt.pkce.challenge,
            &attempt.state,
        );
        let engine = self.arc();
        tokio::spawn(async move { engine.calendar_signing_in(listener, attempt, gone).await });
        Ok(url)
    }

    async fn calendar_signing_in(
        &self,
        listener: TcpListener,
        attempt: Attempt,
        gone: Arc<AtomicBool>,
    ) {
        let number = attempt.number;
        let deadline = self.now() + WAIT;
        let over = self.calendar_sign_in_over(number, &gone);
        tokio::pin!(over);
        // The listener is closed as soon as one callback is taken. `Err(true)`: too late.
        let taken = tokio::select! {
            taken = first_callback(listener, attempt.state.as_str().into()) => Ok(taken),
            () = self.calendar_passed(deadline) => Err(true),
            () = &mut over => Err(false),
        };
        // The browser stays here, so that it gets a page also when the sign-in is cancelled.
        let (browser, granted) = match taken {
            Ok((browser, callback)) => {
                let granted = async {
                    match callback {
                        Callback::Code(code) => self.calendar_granted(&attempt, &code).await,
                        Callback::Cancelled => Err(CANCELLED.into()),
                        Callback::Failed => Err(DENIED_OTHERWISE.into()),
                    }
                };
                let granted = tokio::select! {
                    granted = granted => Some(granted),
                    () = &mut over => None,
                };
                (Some(browser), granted)
            }
            Err(true) => (None, Some(Err(NOT_FINISHED.to_string()))),
            Err(false) => (None, None),
        };
        // Also a connection that ended since it was last looked at.
        let cancelled =
            gone.load(Ordering::SeqCst) || *self.calendar.signin.newest.borrow() != number;
        let Some(granted) = granted.filter(|_| !cancelled) else {
            self.calendar_sign_in_is(number, None);
            last_page(browser, PAGE_CANCELLED).await;
            return;
        };
        // From here on nothing cancels: what is being saved is saved whole.
        let saved = match granted {
            Ok(granted) => self.calendar_save_login(&attempt.client_id, granted).await,
            Err(problem) => Err(problem),
        };
        let (page, problem) = match saved {
            Ok(()) => (PAGE_CONNECTED, None),
            Err(problem) if problem == CANCELLED => (PAGE_CANCELLED, Some(problem)),
            Err(problem) => (PAGE_FAILED, Some(problem)),
        };
        let failed = problem.is_some();
        self.calendar_sign_in_is(
            number,
            problem.map(|problem| SignInState {
                state: SignInStep::Failed,
                problem: Some(problem),
            }),
        );
        last_page(browser, page).await;
        if failed {
            let until = self.now() + TOLD;
            // No longer about the app's connection.
            let no_connection = AtomicBool::new(false);
            tokio::select! {
                () = self.calendar_passed(until) => self.calendar_sign_in_is(number, None),
                () = self.calendar_sign_in_over(number, &no_connection) => {}
            }
        }
    }

    /// Returns at `until` by Core's clock.
    async fn calendar_passed(&self, until: DateTime<Utc>) {
        while self.now() < until {
            sleep(LOOK).await;
        }
    }

    /// Returns when the sign-in `number` is not wanted any more.
    async fn calendar_sign_in_over(&self, number: u64, gone: &AtomicBool) {
        let mut stop = self.stop.subscribe();
        let mut newest = self.calendar.signin.newest.subscribe();
        tokio::select! {
            () = async { let _ = stop.wait_for(|stopping| *stopping).await; } => {}
            () = async { let _ = newest.wait_for(|newest| *newest != number).await; } => {}
            () = async {
                while !gone.load(Ordering::SeqCst) {
                    sleep(LOOK).await;
                }
            } => {}
        }
    }

    /// Writes how the sign-in `number` is, unless a newer one began.
    fn calendar_sign_in_is(&self, number: u64, state: Option<SignInState>) {
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            if *self.calendar.signin.newest.borrow() != number {
                return;
            }
            seen.sign_in = state;
        }
        self.calendar_changed();
    }

    /// Exchanges the code and reads whose it is. An error is the sentence for the owner.
    async fn calendar_granted(&self, attempt: &Attempt, code: &Secret) -> Result<Granted, String> {
        let broker = self.broker.clone();
        let secret = super::super::blocking(self.cfg.secret_timeout, move || {
            broker.calendar_secret(CALENDAR_CLIENT_KEY)
        })
        .await
        .map_err(|_| NO_KEY_STORE)?
        .map_err(|_| NO_KEY_STORE)?;
        let request = oauth::exchange_request(
            &self.cfg.google,
            &attempt.client_id,
            secret.as_ref(),
            code,
            &attempt.pkce.verifier,
            &attempt.redirect,
        );
        let response = self.calendar_ask(request).await?;
        // What an administrator's sentence may repeat.
        let mut sent = vec![code, &attempt.pkce.verifier];
        sent.extend(secret.as_ref());
        let tokens = oauth::token_answer(response.status, &response.body).map_err(|e| match e {
            TokenError::Ended => NOT_ACCEPTED.into(),
            TokenError::BadClient => BAD_CLIENT.into(),
            TokenError::Blocked(said) => blocked(&said, &sent),
            TokenError::Other(status) => not_now(status),
        })?;
        if !oauth::has_both_scopes(&tokens.scopes) {
            return Err(BOTH_NEEDED.into());
        }
        let refresh = tokens.refresh.ok_or(NO_LASTING_LOGIN)?;
        sent.extend([&tokens.access, &refresh]);
        let calendars = self.calendar_list_of(&tokens.access, &sent).await?;
        let primary = calendars.iter().find(|c| c.primary).ok_or(NO_PRIMARY)?;
        let account = if is_address(&primary.id) {
            primary.id.clone()
        } else {
            primary.name.clone()
        };
        Ok(Granted {
            account,
            refresh,
            calendars,
        })
    }

    async fn calendar_ask(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let response = self.http.send(request).await;
        response.map_err(|_| UNREACHABLE.into())
    }

    /// The whole list of calendars; one that was not read whole is not read.
    async fn calendar_list_of(
        &self,
        access: &Secret,
        sent: &[&Secret],
    ) -> Result<Vec<CalendarSeen>, String> {
        let mut calendars = Vec::new();
        let mut next = None;
        for _ in 0..PAGES {
            let mut request =
                calendar::calendar_list_request(&self.cfg.google.api, next.as_deref());
            let bearer = format!("Bearer {}", access.expose());
            request.headers.push(("Authorization".into(), bearer));
            let response = self.calendar_ask(request).await?;
            let body = String::from_utf8_lossy(&response.body);
            if !(200..300).contains(&response.status) {
                return Err(match calendar::google_error(response.status, &body) {
                    GoogleError::Expired => NOT_ACCEPTED.into(),
                    GoogleError::Limited => LATER.into(),
                    GoogleError::NotEnabled => NOT_ENABLED.into(),
                    GoogleError::Blocked(said) => blocked(&said, sent),
                    GoogleError::Other(status) => not_now(status),
                });
            }
            let page = calendar::calendar_list(&body).map_err(|_| NOT_READ)?;
            calendars.extend(page.items.into_iter().map(|c| CalendarSeen {
                id: c.id,
                name: c.name,
                primary: c.primary,
            }));
            next = page.next;
            if next.is_none() {
                return Ok(calendars);
            }
        }
        Err(NOT_READ.into())
    }

    async fn calendar_save_login(&self, client_id: &str, granted: Granted) -> Result<(), String> {
        let account = granted.account;
        self.calendar_add_account(&account, client_id, granted.refresh)
            .await
            .map_err(|e| match e {
                CalendarError::NoClient => CLIENT_CHANGED.into(),
                CalendarError::Refused(why) => why,
                _ => NOT_STORED.to_string(),
            })?;
        // The card shows the calendars at once.
        let mut seen = self.calendar.seen.lock().unwrap();
        // Under the lock: a removal saves the file before it forgets what was seen.
        let file = CalendarFile::load(&self.cfg.data_dir);
        if file.accounts.iter().any(|a| a.account == account) {
            let entry = seen.accounts.entry(account).or_default();
            entry.state = ConnectorState::Connected;
            entry.problem = None;
            entry.calendars = granted.calendars;
        }
        Ok(())
    }
}

/// Google's sentence about a block, and what helps.
fn blocked(said: &str, sent: &[&Secret]) -> String {
    format!("{} {MUST_ALLOW}", oauth::sentence(said, sent))
}

fn not_now(status: u16) -> String {
    match status {
        429 | 500.. => LATER.into(),
        _ => format!("Google answered with status {status}."),
    }
}

/// Whether the id of a calendar looks like a mail address.
fn is_address(id: &str) -> bool {
    let plain = !id.contains(|c: char| c.is_whitespace() || c.is_control());
    plain
        && id.len() <= 320
        && id.split_once('@').is_some_and(|(name, domain)| {
            !name.is_empty() && domain.contains('.') && !domain.contains('@')
        })
}

// ---- the listener ----

/// Reads requests until one is the callback with `state`; everything else is answered with 404
/// or dropped. Closes the listener and every other connection when it returns.
async fn first_callback(listener: TcpListener, state: Arc<str>) -> (TcpStream, Callback) {
    let mut open = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept(), if open.len() < REQUESTS_AT_ONCE => match accepted {
                Ok((stream, _)) => {
                    open.spawn(timeout(REQUEST_TIME, one_request(stream, state.clone())));
                }
                Err(_) => sleep(LOOK).await,
            },
            Some(read) = open.join_next() => {
                if let Ok(Ok(Some(taken))) = read {
                    return taken;
                }
            }
        }
    }
}

async fn one_request(mut stream: TcpStream, state: Arc<str>) -> Option<(TcpStream, Callback)> {
    let mut head = vec![0; LONGEST_REQUEST];
    let mut read = 0;
    // To the empty line after the headers.
    loop {
        let more = stream.read(&mut head[read..]).await.ok()?;
        // The end, or no room left.
        if more == 0 {
            return None;
        }
        // Only what is new, and the end of what was there.
        let from = read.saturating_sub(3);
        read += more;
        if head[from..read].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let line = head[..read].split(|b| *b == b'\r').next()?;
    match callback_of(line, &state) {
        Some(callback) => Some((stream, callback)),
        None => {
            let _ = reply(&mut stream, "404 Not Found", "").await;
            None
        }
    }
}

/// `GET /callback?state=…&code=…` or `…&error=…` with the right `state`.
fn callback_of(line: &[u8], state: &str) -> Option<Callback> {
    let mut words = std::str::from_utf8(line).ok()?.split(' ');
    let (method, target) = (words.next()?, words.next()?);
    if method != "GET" || !target.starts_with("/callback?") {
        return None;
    }
    let url = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let value = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    // 32 random bytes, compared as a whole.
    if value("state")? != state {
        return None;
    }
    if let Some(error) = value("error") {
        return Some(match error.as_str() {
            "access_denied" => Callback::Cancelled,
            _ => Callback::Failed,
        });
    }
    let code = value("code").filter(|code| !code.is_empty())?;
    Some(Callback::Code(Secret::new(code)))
}

/// Tells the browser, when one waits, how it ended.
async fn last_page(browser: Option<TcpStream>, page: &'static str) {
    if let Some(mut browser) = browser {
        let _ = timeout(REQUEST_TIME, reply(&mut browser, "200 OK", page)).await;
    }
}

/// A page of fixed words, and the end of the connection.
async fn reply(stream: &mut TcpStream, status: &str, page: &'static str) -> std::io::Result<()> {
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await
}
