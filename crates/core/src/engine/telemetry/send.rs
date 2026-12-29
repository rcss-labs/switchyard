//! The one task that sends, every 60 seconds while the switch is on, and what `telemetry.status`,
//! `telemetry.preview` and `telemetry.test` answer.
//!
//! No lock of this file is held over an `await`, so Test, the preview and the status are answered
//! while a send waits for its collector.

use super::render::{self, Rendered, Resource};
use super::tokens::Counted;
use super::{own, Copy, Extra, Leaves, LimitRow, TokenRow};
use crate::engine::{internal, Engine};
use chrono::{DateTime, Local, Utc};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use switchyard_proto::{
    endpoint_base, AgentKind, Limits, RpcError, Session, TelemetryPreview, TelemetrySettings,
    TelemetryStatus, TelemetryTested, TelemetryTool, LEAVES_COST, LEAVES_TOKENS, LEAVES_TOOL_CALLS,
    STATE_OFF, STATE_OK, STATE_PROBLEM, STATE_WAITING,
};

/// How often the sender looks at the setting; nothing tells it of a change.
const TICK: Duration = Duration::from_secs(1);
/// Between two sends, and before the first try after a failure.
const PERIOD: Duration = Duration::from_secs(60);
/// The longest wait for a next try, also when the collector asks for more.
const SLOWEST: Duration = Duration::from_secs(600);
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How often removed agents are folded into the totals while the switch is off.
const FOLD_EVERY: Duration = Duration::from_secs(60);
/// Of a request.
const MOST_BYTES: usize = 1_000_000;
/// Of an answer's body that is read.
const MOST_ANSWER_BYTES: usize = 64 * 1024;
/// Of the collector's text that is shown.
const MOST_TEXT: usize = 200;

const PATH: &str = "/v1/metrics";
const NOT_ALLOWED: &str = "Use https, or http to this computer.";
const NOT_BUILT: &str = "Switchyard could not put the figures together.";
const NOT_READ: &str = "Switchyard could not read its own figures.";
const TOO_MUCH: &str = "There are too many figures to send: more than 1 MB.";
const NOT_SAVED: &str =
    "Switchyard cannot save telemetry.json; after a restart tokens could be counted wrongly.";

/// What the sender remembers, also for the apps.
#[derive(Default)]
pub(crate) struct SenderState {
    client: OnceLock<reqwest::Client>,
    told: Mutex<Told>,
    book: Mutex<Book>,
    /// The switch was off since tokens were last counted: what grew since is not counted. A
    /// start of Core with the switch on counts what grew meanwhile; only an `off` skips it.
    was_off: AtomicBool,
    /// Run between listing the agents and the recorder's copy.
    #[cfg(test)]
    between: Mutex<Option<Hook>>,
}

#[cfg(test)]
type Hook = Box<dyn FnMut(&Engine) + Send>;

#[derive(Default, Clone)]
struct Told {
    /// The address that all of this is about.
    endpoint: String,
    /// None: nothing was refused yet.
    state: Option<&'static str>,
    problem: Option<String>,
    last_sent_at: Option<DateTime<Utc>>,
    last_answer: Option<String>,
    figures: u32,
    without_names: bool,
    next_try_at: Option<DateTime<Utc>>,
}

/// The counting of tokens. Only the sender changes it; the preview takes a clone.
#[derive(Default)]
struct Book {
    counted: Option<Counted>,
    /// The totals as they are in the file.
    saved: Vec<TokenRow>,
    /// The last save did not work.
    unsaved: bool,
}

impl Book {
    fn counted(&mut self) -> &mut Counted {
        self.counted.get_or_insert_with(Counted::default)
    }

    fn save(&mut self, rows: Vec<TokenRow>) {
        match self.counted().save() {
            Ok(()) => {
                self.saved = rows;
                self.unsaved = false;
            }
            Err(e) => {
                tracing::warn!("telemetry.json not saved: {e}");
                self.unsaved = true;
            }
        }
    }
}

/// A panic elsewhere must not stop telemetry: what these locks guard is replaced whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SenderState {
    fn told<T>(&self, with: impl FnOnce(&mut Told) -> T) -> T {
        with(&mut lock(&self.told))
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        lock(&self.book)
    }
}

/// What a collector's answer means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// A `STATE_*` word.
    pub state: &'static str,
    /// The sentence of the spec's table.
    pub problem: Option<String>,
    /// How long the collector asked to wait.
    pub wait: Option<Duration>,
}

/// `status` is 0 when there was no answer. `pace` is how long the sender waits after a failure
/// when the collector names no time, and `figures` how many data points were sent.
pub(crate) fn outcome(
    status: u16,
    retry_after: Option<&str>,
    body: &str,
    now: DateTime<Utc>,
    pace: Duration,
    figures: u32,
) -> Outcome {
    if (200..300).contains(&status) {
        return Outcome {
            state: STATE_OK,
            problem: dropped(body, figures),
            wait: None,
        };
    }
    let wait = retry_after.and_then(|value| asked_wait(value, now));
    let next = (now + wait.unwrap_or(pace))
        .with_timezone(&Local)
        .format("%H:%M");
    let (state, problem) = match status {
        0 | 408 | 502 | 503 | 504 => (
            STATE_WAITING,
            format!("The collector does not answer. The figures are kept; next try {next}."),
        ),
        429 => (
            STATE_WAITING,
            format!("The collector asks to slow down. Next try {next}."),
        ),
        401 | 403 => (
            STATE_PROBLEM,
            "This collector asks for a login, and Switchyard has none to give yet. Use a \
             collector on this computer."
                .into(),
        ),
        404 => (
            STATE_PROBLEM,
            "This address takes no OTLP. It should end before /v1/\u{2026}.".into(),
        ),
        _ => {
            let mut text = in_a_sentence(&message_of(body));
            if text.is_empty() {
                text = format!("HTTP {status}");
            }
            (
                STATE_PROBLEM,
                format!("The collector did not accept the data: {text}."),
            )
        }
    };
    Outcome {
        state,
        problem: Some(problem),
        wait,
    }
}

/// `Retry-After`, in seconds or as a date.
fn asked_wait(value: &str, now: DateTime<Utc>) -> Option<Duration> {
    let value = value.trim();
    let wait = match value.parse::<u64>() {
        Ok(seconds) => Duration::from_secs(seconds),
        Err(_) => {
            let at = DateTime::parse_from_rfc2822(value).ok()?;
            (at.with_timezone(&Utc) - now).to_std().unwrap_or_default()
        }
    };
    // Never sooner than a send that was taken would be followed by the next.
    Some(wait.clamp(PERIOD, SLOWEST))
}

/// The pace after `failures` failures in a row, the first being 1.
fn pace(failures: u32) -> Duration {
    (PERIOD * (1 << failures.saturating_sub(1).min(4))).min(SLOWEST)
}

/// The sentence for a partial success that dropped something.
fn dropped(body: &str, figures: u32) -> Option<String> {
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    let partial = body.get("partialSuccess")?;
    let rejected = partial.get("rejectedDataPoints")?;
    // A number of 64 bits is a string in OTLP's JSON; a plain number is taken too.
    let rejected = rejected
        .as_u64()
        .or_else(|| rejected.as_str()?.parse().ok())
        .filter(|n| *n > 0)?;
    let text = partial.get("errorMessage").and_then(|m| m.as_str());
    let text = in_a_sentence(text.unwrap_or_default());
    let said = format!("The collector dropped {rejected} of {figures} figures");
    Some(match text.is_empty() {
        true => format!("{said}."),
        false => format!("{said}: {text}."),
    })
}

/// The message of an OTLP error body, else the body.
fn message_of(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| Some(v.get("message")?.as_str()?.to_string()))
        .unwrap_or_else(|| body.to_string())
}

/// A collector's text as it may be shown: nothing that cannot be seen or that turns the reading
/// direction, and not long.
fn plain(text: &str) -> String {
    let unseen = |c: char| {
        c.is_control()
            || matches!(c,
                '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    let shown: String = text
        .chars()
        .filter(|c| !unseen(*c))
        .take(MOST_TEXT)
        .collect();
    shown.trim().to_string()
}

/// `plain` without its own full stop: the sentence around it brings one.
fn in_a_sentence(text: &str) -> String {
    plain(text)
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

/// The client for the collector: 10 seconds, no redirect, no proxy.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("switchyard")
        .timeout(ANSWER_LIMIT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        // Once a minute: no connection is kept for that long.
        .pool_max_idle_per_host(0)
        .build()
        // Only a broken TLS setup; a default client would follow redirects and use a proxy.
        .expect("the client for the collector")
}

/// Where to post. None for an address that is not allowed, also one that was stored while the
/// switch was off, and for one the client cannot read.
fn metrics_url(endpoint: &str) -> Option<reqwest::Url> {
    reqwest::Url::parse(&format!("{}{PATH}", endpoint_base(endpoint)?)).ok()
}

struct Answer {
    /// 0: none.
    status: u16,
    retry_after: Option<String>,
    body: String,
    /// Why there is none.
    failed: Option<&'static str>,
}

async fn post(engine: &Engine, url: reqwest::Url, body: String) -> Answer {
    let client = engine.telemetry.sender.client.get_or_init(client);
    let sent = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await;
    let mut response = match sent {
        Ok(response) => response,
        Err(e) => {
            let failed = if e.is_timeout() {
                "No answer within 10 seconds."
            } else if e.is_connect() {
                "No connection to the collector."
            } else {
                "The collector did not answer."
            };
            return Answer {
                status: 0,
                retry_after: None,
                body: String::new(),
                failed: Some(failed),
            };
        }
    };
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut read = Vec::new();
    // A body that ends early or takes too long leaves what there is.
    while read.len() < MOST_ANSWER_BYTES {
        let Ok(Some(chunk)) = response.chunk().await else {
            break;
        };
        let room = MOST_ANSWER_BYTES - read.len();
        read.extend_from_slice(&chunk[..chunk.len().min(room)]);
    }
    Answer {
        status,
        retry_after,
        body: String::from_utf8_lossy(&read).into_owned(),
        failed: None,
    }
}

/// Runs what reads files or the store off the async threads.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(work).await.map_err(internal)
}

/// What Core finds of each tool's own telemetry, after the owner's overrule. Reads files.
fn findings(engine: &Engine, settings: &TelemetrySettings) -> [(AgentKind, own::Finding); 2] {
    let env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let [claude, codex] = own::look(&engine.cfg.home, &engine.cfg.programs, &env);
    let decide = |agent, found, overrule| (agent, own::decide(agent, found, overrule));
    [
        decide(AgentKind::Claude, claude, &settings.own.claude),
        decide(AgentKind::Codex, codex, &settings.own.codex),
    ]
}

fn tool(agent: AgentKind, found: own::Finding) -> TelemetryTool {
    let Leaves {
        tokens,
        cost,
        tool_calls,
        subagents,
    } = found.leaves;
    let leaves = [
        (tokens, LEAVES_TOKENS),
        (cost, LEAVES_COST),
        (tool_calls || subagents, LEAVES_TOOL_CALLS),
    ];
    TelemetryTool {
        agent,
        sends_itself: found.sends_itself,
        why: found.why,
        leaves: leaves
            .iter()
            .filter(|(left, _)| *left)
            .map(|(_, word)| word.to_string())
            .collect(),
    }
}

/// The limits that `limits.get` knows; no provider is asked.
async fn limit_rows(engine: &Engine) -> Vec<LimitRow> {
    let limits = engine
        .limits_get()
        .await
        .ok()
        .and_then(|value| serde_json::from_value::<Limits>(value).ok());
    let tools = limits.map(|l| l.tools).unwrap_or_default();
    tools
        .into_iter()
        .flat_map(|tool| {
            let (agent, host) = (tool.agent, tool.host);
            tool.windows.into_iter().filter_map(move |window| {
                Some(LimitRow {
                    agent,
                    host: host.clone(),
                    window: window.id,
                    minutes: window.minutes,
                    used: (window.used_percent? / 100.0).clamp(0.0, 1.0),
                })
            })
        })
        .collect()
}

/// The recorder's figures of now. The time is taken before the agents are listed, so that one
/// seen after the list is not taken for a removed one; nothing is awaited in between.
fn copy_now(engine: &Engine) -> Result<(Copy, Vec<Session>), &'static str> {
    let now = engine.now();
    // Without the list every agent would be taken for removed.
    let sessions = engine.store.list_sessions().map_err(|e| {
        tracing::warn!("telemetry: the agents were not read: {e}");
        NOT_READ
    })?;
    #[cfg(test)]
    if let Some(hook) = lock(&engine.telemetry.sender.between).as_mut() {
        hook(engine);
    }
    let alive: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    Ok((engine.telemetry.recorder.copy(now, &alive), sessions))
}

/// The totals of the tokens with the store's growth, and the installation's id.
///
/// `send` counts for good. Without it, for the preview, a clone counts and nothing is changed.
fn tokens(engine: &Engine, send: bool) -> Result<(Vec<TokenRow>, String), &'static str> {
    let state = &engine.telemetry.sender;
    // The id is made in the sender's own, so that the preview shows the one that will be sent.
    let (mut counted, id) = {
        let mut book = state.book();
        let counted = book
            .counted
            .get_or_insert_with(|| Counted::load(&engine.cfg.data_dir));
        let id = counted.installation_id();
        (counted.clone(), id)
    };
    let forget = state.was_off.load(Ordering::SeqCst) || (!send && !engine.settings().telemetry.on);
    if forget {
        counted.forget();
    }
    // Never grown with what could not be read: that would forget what was counted.
    let totals = engine.store.usage_by_agent_and_model().map_err(|e| {
        tracing::warn!("telemetry: the usage was not read: {e}");
        NOT_READ
    })?;
    let rows = counted.grow(&totals, engine.now());
    if send {
        state.was_off.store(false, Ordering::SeqCst);
        let mut book = state.book();
        book.counted = Some(counted);
        // Saved at once when the collector has nothing to take first: the first look, also
        // after the switch was off. Growth waits until the collector took it.
        if forget || rows == book.saved {
            book.save(rows.clone());
        }
    }
    Ok((rows, id))
}

struct Built {
    rendered: Rendered,
    without_names: bool,
    tokens: Vec<TokenRow>,
}

/// The request with the figures of now. Reads files and the store.
fn build(
    engine: &Engine,
    settings: &TelemetrySettings,
    limits: Vec<LimitRow>,
    send: bool,
) -> Result<Built, &'static str> {
    let (rows, installation_id) = tokens(engine, send)?;
    let leaves: BTreeMap<AgentKind, Leaves> = findings(engine, settings)
        .into_iter()
        .map(|(agent, found)| (agent, found.leaves))
        .collect();
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let resource = Resource {
        version: env!("CARGO_PKG_VERSION").into(),
        installation_id,
        os: os.into(),
    };
    let (copy, _) = copy_now(engine)?;
    let extra = Extra {
        tokens: rows.clone(),
        limits,
    };
    let (rendered, without_names) = render::render_within(
        &copy,
        &extra,
        &settings.names,
        &leaves,
        &resource,
        MOST_BYTES,
    );
    Ok(Built {
        rendered,
        without_names,
        tokens: rows,
    })
}

/// Builds off the async threads; a panic in it is a failure like another.
async fn built(
    engine: &Engine,
    settings: &TelemetrySettings,
    send: bool,
) -> Result<Built, &'static str> {
    let limits = limit_rows(engine).await;
    let (engine, settings) = (engine.arc(), settings.clone());
    off_thread(move || build(&engine, &settings, limits, send))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("telemetry: the request was not built: {}", e.message);
            Err(NOT_BUILT)
        })
}

/// What the loop keeps from tick to tick.
#[derive(Default)]
struct Sender {
    settings: Option<TelemetrySettings>,
    failures: u32,
    next: Option<DateTime<Utc>>,
    folded_at: Option<DateTime<Utc>>,
}

impl Sender {
    async fn tick(&mut self, engine: &Arc<Engine>) {
        // A setting that cannot be read now is not taken for "off".
        let Some(settings) = setting(engine) else {
            return;
        };
        let state = &engine.telemetry.sender;
        let now = engine.now();
        if self.settings.as_ref() != Some(&settings) {
            // The pace and the problem were the old setting's, and the answers the old address's.
            self.failures = 0;
            self.next = None;
            state.told(|t| {
                if t.endpoint != settings.endpoint {
                    *t = Told::default();
                }
                t.state = None;
                t.problem = None;
                t.next_try_at = None;
            });
            self.settings = Some(settings.clone());
        }
        if !settings.on {
            state.was_off.store(true, Ordering::SeqCst);
            self.fold(engine, now).await;
            return;
        }
        // Also due when the clock was set back by more than any wait.
        let waits = self
            .next
            .is_some_and(|next| (next - now).to_std().is_ok_and(|left| left <= SLOWEST));
        if !waits {
            self.send(engine, &settings, now).await;
        }
    }

    /// While off: the recorder still folds removed agents, so that its memory does not grow.
    async fn fold(&mut self, engine: &Engine, now: DateTime<Utc>) {
        if self
            .folded_at
            .is_some_and(|at| (now - at).to_std().is_ok_and(|past| past < FOLD_EVERY))
        {
            return;
        }
        let engine = engine.arc();
        let folded = off_thread(move || copy_now(&engine).is_ok()).await;
        if folded.unwrap_or(false) {
            self.folded_at = Some(now);
        }
    }

    /// Counts a failure and tells the apps; the next try comes at the slower pace.
    fn failed(
        &mut self,
        engine: &Engine,
        endpoint: &str,
        state: &'static str,
        problem: String,
        wait: Option<Duration>,
    ) {
        self.failures = self.failures.saturating_add(1);
        self.next = Some(engine.now() + wait.unwrap_or(pace(self.failures)));
        engine.telemetry.sender.told(|t| {
            t.endpoint = endpoint.into();
            t.state = Some(state);
            t.problem = Some(problem);
            t.next_try_at = self.next;
        });
    }

    async fn send(
        &mut self,
        engine: &Arc<Engine>,
        settings: &TelemetrySettings,
        now: DateTime<Utc>,
    ) {
        // The status says so by itself; nothing is counted or connected to.
        let Some(url) = metrics_url(&settings.endpoint) else {
            self.fold(engine, now).await;
            self.next = Some(now + PERIOD);
            return;
        };
        let endpoint = &settings.endpoint;
        let built = match built(engine, settings, true).await {
            Ok(built) => built,
            Err(problem) => {
                return self.failed(engine, endpoint, STATE_PROBLEM, problem.into(), None)
            }
        };
        if built.rendered.body.len() > MOST_BYTES {
            return self.failed(engine, endpoint, STATE_PROBLEM, TOO_MUCH.into(), None);
        }
        // Switched off or sent elsewhere meanwhile: the next tick sees to it.
        if setting(engine).as_ref() != Some(settings) {
            return;
        }
        let figures = built.rendered.figures;
        let answer = post(engine, url, built.rendered.body).await;
        let answered = engine.now();
        let outcome = outcome(
            answer.status,
            answer.retry_after.as_deref(),
            &answer.body,
            answered,
            pace(self.failures + 1),
            figures,
        );
        let current = setting(engine);
        let state = &engine.telemetry.sender;
        // Off writes no file.
        // A request that the collector took and answered too late counts as not taken: its
        // growth stays unsaved, and if Core stops before a later send is taken, it is counted
        // again after the start.
        if outcome.state == STATE_OK && current.as_ref().is_some_and(|s| s.on) {
            let rows = built.tokens;
            let engine = engine.clone();
            let saving = off_thread(move || engine.telemetry.sender.book().save(rows));
            if saving.await.is_err() {
                state.book().unsaved = true;
            }
        }
        if current.as_ref() != Some(settings) {
            return;
        }
        if answer.status != 0 {
            state.told(|t| {
                t.last_sent_at = Some(answered);
                t.last_answer = Some(answer.status.to_string());
                t.figures = figures;
                t.without_names = built.without_names;
            });
        }
        if outcome.state != STATE_OK {
            let problem = outcome.problem.unwrap_or_default();
            return self.failed(engine, endpoint, outcome.state, problem, outcome.wait);
        }
        self.failures = 0;
        self.next = Some(now + PERIOD);
        let unsaved = state.book().unsaved;
        state.told(|t| {
            t.endpoint = endpoint.clone();
            t.state = Some(if unsaved { STATE_PROBLEM } else { STATE_OK });
            t.problem = match unsaved {
                true => Some(NOT_SAVED.into()),
                false => outcome.problem,
            };
            t.next_try_at = None;
        });
    }
}

/// The setting as it is stored now; None when it cannot be read.
fn setting(engine: &Engine) -> Option<TelemetrySettings> {
    let stored = engine.store.get_settings().ok()?;
    Some(stored.unwrap_or_default().telemetry)
}

/// Tells the recorder of the stored agents.
fn observe_stored(engine: &Engine) {
    match engine.store.list_sessions() {
        Ok(sessions) => {
            for listed in sessions {
                // Read again: it may have changed or gone since the list, and must not change
                // between the read and the telling.
                let _guard = engine.session_lock.lock().unwrap();
                let Ok(Some(session)) = engine.store.get_session(&listed.id) else {
                    continue;
                };
                let shown = engine.shown(session);
                engine.telemetry.recorder.observe(&shown, engine.now());
            }
        }
        Err(e) => tracing::warn!("telemetry: the agents were not read: {e}"),
    }
}

/// Sends while the switch is on. The recorder only knows what `emit_session` told it, so this
/// also has to tell it of the stored agents once, at the start.
pub(in crate::engine) async fn send_loop(engine: Arc<Engine>) {
    // Before anything is awaited: a switch that is on again by the first tick was off at this
    // start all the same.
    if setting(&engine).is_some_and(|s| !s.on) {
        engine
            .telemetry
            .sender
            .was_off
            .store(true, Ordering::SeqCst);
    }
    let observer = engine.clone();
    // A panic in it must not end the sender.
    if let Err(e) = off_thread(move || observe_stored(&observer)).await {
        tracing::warn!("telemetry: the agents were not observed: {}", e.message);
    }
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut stop = engine.stop.subscribe();
    let mut sender = Sender::default();
    let sending = async {
        loop {
            ticker.tick().await;
            sender.tick(&engine).await;
        }
    };
    tokio::select! {
        _ = sending => {}
        _ = stop.changed() => {}
    }
}

pub(super) async fn status(engine: &Engine) -> Result<TelemetryStatus, RpcError> {
    let settings = engine.settings().telemetry;
    let (reader, own) = (engine.arc(), settings.clone());
    let tools = off_thread(move || findings(&reader, &own))
        .await?
        .map(|(agent, found)| tool(agent, found))
        .into();
    let mut told = engine.telemetry.sender.told(|t| t.clone());
    // Another address's answers are never shown, also before the sender saw the change.
    if told.endpoint != settings.endpoint {
        told = Told::default();
    }
    let (state, problem, next_try_at) = if !settings.on {
        (STATE_OFF, None, None)
    } else if metrics_url(&settings.endpoint).is_none() {
        (STATE_PROBLEM, Some(NOT_ALLOWED.to_string()), None)
    } else {
        let state = told.state.unwrap_or(STATE_OK);
        (state, told.problem, told.next_try_at)
    };
    Ok(TelemetryStatus {
        state: state.into(),
        problem,
        last_sent_at: told.last_sent_at,
        last_answer: told.last_answer,
        figures: told.figures,
        without_names: told.without_names,
        next_try_at,
        tools,
    })
}

/// The request the next send would have. Nothing is sent, written or counted.
pub(super) async fn preview(engine: &Engine) -> Result<TelemetryPreview, RpcError> {
    let settings = engine.settings().telemetry;
    let built = built(engine, &settings, false).await.map_err(internal)?;
    Ok(TelemetryPreview {
        path: PATH.into(),
        body: built.rendered.body,
    })
}

/// One request without data to the saved address, also while the switch is off.
pub(super) async fn test(engine: &Engine) -> TelemetryTested {
    let Some(url) = metrics_url(&engine.settings().telemetry.endpoint) else {
        return TelemetryTested {
            ok: false,
            answer: NOT_ALLOWED.into(),
        };
    };
    let answer = post(engine, url, r#"{"resourceMetrics":[]}"#.into()).await;
    TelemetryTested {
        ok: (200..300).contains(&answer.status),
        answer: match answer.failed {
            Some(why) => why.into(),
            None => format!("{} {}", answer.status, plain(&answer.body))
                .trim_end()
                .to_string(),
        },
    }
}

#[cfg(test)]
// Shared with the integration tests, which use more of it.
#[allow(dead_code)]
#[path = "../../../tests/common/collector.rs"]
mod collector;

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-26T14:05:00Z".parse().unwrap()
    }

    fn clock(at: DateTime<Utc>) -> String {
        at.with_timezone(&Local).format("%H:%M").to_string()
    }

    fn answered(status: u16, retry_after: Option<&str>, body: &str) -> Outcome {
        outcome(status, retry_after, body, now(), PERIOD, 212)
    }

    #[test]
    fn every_answer_has_its_sentence() {
        let next = clock(now() + PERIOD);
        let silent =
            format!("The collector does not answer. The figures are kept; next try {next}.");
        let login = "This collector asks for a login, and Switchyard has none to give yet. Use a \
                     collector on this computer.";
        let refused = "The collector did not accept the data: bad point.";
        let slow = format!("The collector asks to slow down. Next try {next}.");
        for (status, body, state, problem) in [
            (0, "", STATE_WAITING, silent.as_str()),
            (408, "", STATE_WAITING, &silent),
            (502, "", STATE_WAITING, &silent),
            (503, "", STATE_WAITING, &silent),
            (504, "", STATE_WAITING, &silent),
            (429, "", STATE_WAITING, &slow),
            (401, "", STATE_PROBLEM, login),
            (403, "", STATE_PROBLEM, login),
            (
                404,
                "page not found",
                STATE_PROBLEM,
                "This address takes no OTLP. It should end before /v1/\u{2026}.",
            ),
            (400, "bad point", STATE_PROBLEM, refused),
            (415, r#"{"message":"bad point"}"#, STATE_PROBLEM, refused),
            (
                500,
                "",
                STATE_PROBLEM,
                "The collector did not accept the data: HTTP 500.",
            ),
        ] {
            let got = answered(status, None, body);
            assert_eq!(
                (got.state, got.problem.as_deref()),
                (state, Some(problem)),
                "{status}"
            );
        }
        let ok = answered(200, None, "{}");
        assert_eq!((ok.state, ok.problem), (STATE_OK, None));
        let none = answered(
            200,
            None,
            r#"{"partialSuccess":{"rejectedDataPoints":"0"}}"#,
        );
        assert_eq!(none.problem, None);
        let some = answered(
            200,
            None,
            r#"{"partialSuccess":{"rejectedDataPoints":3,"errorMessage":"too old"}}"#,
        );
        assert_eq!(
            some.problem.as_deref(),
            Some("The collector dropped 3 of 212 figures: too old.")
        );
    }

    #[test]
    fn the_pace_doubles_up_to_ten_minutes() {
        let paces: Vec<u64> = [1, 2, 3, 4, 5, 6, u32::MAX]
            .map(|n| pace(n).as_secs())
            .into();
        assert_eq!(paces, [60, 120, 240, 480, 600, 600, 600]);
    }

    #[test]
    fn retry_after_is_seconds_or_a_date_and_at_most_ten_minutes() {
        let wait = |value| answered(429, Some(value), "").wait.map(|w| w.as_secs());
        assert_eq!(wait("90"), Some(90));
        // Never sooner than the sender would send anyway.
        assert_eq!(wait("1"), Some(60));
        assert_eq!(wait("Sat, 26 Dec 2026 14:05:01 GMT"), Some(60));
        assert_eq!(wait("86400"), Some(600));
        assert_eq!(wait("Sat, 26 Dec 2026 14:08:00 GMT"), Some(180));
        // Never at once again, however the collector asks.
        assert_eq!(wait("0"), Some(60));
        assert_eq!(wait("Sat, 26 Dec 2026 14:00:00 GMT"), Some(60));
        assert_eq!(wait("soon"), None);
        let later = answered(429, Some("300"), "").problem.unwrap();
        assert!(later.contains(&clock(now() + Duration::from_secs(300))));
    }

    struct NoCommands;
    impl switchyard_secrets::CommandRunner for NoCommands {
        fn run(
            &self,
            _: &switchyard_secrets::CommandSpec,
        ) -> std::io::Result<switchyard_secrets::CommandOutput> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    /// An engine of its own folder, without its loops, sending to `endpoint`.
    fn engine(dir: &std::path::Path, endpoint: &str) -> Arc<Engine> {
        let mut cfg = crate::config::CoreConfig::from_env().unwrap();
        cfg.home = dir.to_path_buf();
        cfg.data_dir = dir.to_path_buf();
        cfg.programs = Arc::new(switchyard_runner::programs::ProgramFinder::new(
            dir.to_path_buf(),
            None,
            "/usr/bin:/bin".into(),
        ));
        let store = switchyard_store::Store::open(dir.join("db")).unwrap();
        let http = switchyard_intake::FakeHttp::new(|_| {
            switchyard_intake::HttpResponse::json(200, &serde_json::json!({}))
        });
        let engine = Engine::new(
            cfg,
            Arc::new(store),
            Arc::new(switchyard_secrets::Broker::new(Arc::new(NoCommands))),
            Arc::new(http),
            crate::bus::EventBus::new(),
        );
        let mut settings = switchyard_proto::Settings::default();
        settings.telemetry.on = true;
        settings.telemetry.endpoint = endpoint.into();
        settings.telemetry.names.agents = true;
        engine.store.put_settings(&settings).unwrap();
        engine
    }

    fn while_building(engine: &Engine, hook: impl FnMut(&Engine) + Send + 'static) {
        *lock(&engine.telemetry.sender.between) = Some(Box::new(hook));
    }

    #[tokio::test]
    async fn a_panic_while_building_is_a_problem_and_the_sender_goes_on() {
        let collector = collector::Collector::start().await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), &collector.url);
        let mut sender = Sender::default();
        sender.tick(&engine).await;
        assert_eq!(collector.requests().len(), 1);
        let id = engine.telemetry.sender.book().counted().installation_id();
        used(&engine, 100);

        sender.next = None;
        while_building(&engine, |_| panic!("made by the test"));
        sender.tick(&engine).await;
        let told = status(&engine).await.unwrap();
        assert_eq!(told.state, STATE_PROBLEM);
        assert_eq!(told.problem.as_deref(), Some(NOT_BUILT));
        assert!(told.next_try_at.is_some());
        assert_eq!(collector.requests().len(), 1);

        *lock(&engine.telemetry.sender.between) = None;
        sender.next = None;
        sender.tick(&engine).await;
        assert_eq!(status(&engine).await.unwrap().state, STATE_OK);
        assert_eq!(collector.requests().len(), 2);
        assert_eq!(
            engine.telemetry.sender.book().counted().installation_id(),
            id
        );
        // What was counted before and during the panic is still there.
        let body = &collector.requests()[1].body;
        assert!(body.contains(r#""asInt":"100""#), "{body}");
    }

    /// An agent of the store that has used `input` tokens by now.
    fn used(engine: &Engine, input: u64) {
        let session: Session = serde_json::from_value(serde_json::json!({
            "id": "s", "name": "n", "agent": "claude", "host": "local",
            "workspace_kind": "scratch", "path": "/tmp/x", "tmux_target": "t",
            "state": "running", "created_at": "2026-12-26T10:00:00Z",
        }))
        .unwrap();
        engine.store.upsert_session(&session).unwrap();
        let usage = switchyard_proto::TokenUsage {
            input_tokens: input,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost_usd: 0.5,
            unpriced_models: Vec::new(),
        };
        engine
            .store
            .set_usage_total(
                "s",
                switchyard_proto::AgentKind::Claude,
                engine.now().date_naive(),
                &usage,
            )
            .unwrap();
    }

    #[tokio::test]
    async fn switched_off_during_the_post_nothing_is_saved_or_told() {
        let collector = collector::Collector::start().await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), &collector.url);
        used(&engine, 7);
        let mut sender = Sender::default();
        sender.tick(&engine).await;
        let file = || std::fs::read_to_string(dir.path().join("telemetry.json")).unwrap();
        let (saved, told) = (file(), status(&engine).await.unwrap());

        used(&engine, 107);
        collector.answer_after(Duration::from_secs(1));
        sender.next = None;
        let switching_off = async {
            while collector.requests().len() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let mut settings = engine.settings();
            settings.telemetry.on = false;
            engine.store.put_settings(&settings).unwrap();
        };
        tokio::join!(sender.tick(&engine), switching_off);
        assert_eq!(file(), saved);
        let after = status(&engine).await.unwrap();
        assert_eq!(after.state, STATE_OFF);
        assert_eq!(
            (after.last_sent_at, after.figures),
            (told.last_sent_at, told.figures)
        );
    }

    #[tokio::test]
    async fn switched_off_while_the_request_is_built_nothing_is_sent() {
        let collector = collector::Collector::start().await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), &collector.url);
        while_building(&engine, |engine| {
            let mut settings = engine.settings();
            settings.telemetry.on = false;
            engine.store.put_settings(&settings).unwrap();
        });
        Sender::default().tick(&engine).await;
        assert_eq!(collector.connections(), 0);
        assert_eq!(status(&engine).await.unwrap().state, STATE_OFF);
    }

    #[tokio::test]
    async fn an_agent_first_seen_while_the_list_is_read_is_not_taken_for_removed() {
        let collector = collector::Collector::start().await;
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), &collector.url);
        // Not in the store, as one that is made just after the list was read.
        while_building(&engine, |engine| {
            let session: Session = serde_json::from_value(serde_json::json!({
                "id": "late", "name": "late one", "agent": "claude", "host": "local",
                "workspace_kind": "scratch", "path": "/tmp/x", "tmux_target": "t",
                "state": "running", "created_at": "2026-12-26T10:00:00Z",
            }))
            .unwrap();
            engine.telemetry.recorder.observe(&session, engine.now());
        });
        Sender::default().tick(&engine).await;
        assert!(collector.requests()[0].body.contains("late one"));
    }

    /// Run by the test below in a process of its own, whose environment names a proxy.
    #[tokio::test]
    async fn proxy_child() {
        if std::env::var_os("SWY_TEST_PROXY_CHILD").is_none() {
            return;
        }
        let url = "http://collector.invalid/v1/metrics";
        // The environment counts for a client that is not told otherwise.
        let usual = reqwest::Client::new().post(url).send().await;
        assert!(usual.is_ok_and(|answer| answer.status() == 200));
        assert!(client().post(url).send().await.is_err());
    }

    #[tokio::test]
    async fn a_proxy_of_the_environment_is_not_used() {
        let proxy = collector::Collector::start().await;
        let child = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "engine::telemetry::send::tests::proxy_child"])
            .env_clear()
            .env("SWY_TEST_PROXY_CHILD", "1")
            .env("http_proxy", &proxy.url)
            .output()
            .await
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        assert_eq!(proxy.requests().len(), 1);
    }
}
