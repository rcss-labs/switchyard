//! The one task that sends, every 60 seconds while the switch is on, and what `telemetry.status`,
//! `telemetry.preview` and `telemetry.test` answer.
//!
//! No lock of this file is held over an `await`, so Test, the preview and the status are answered
//! while a send waits for its collector.

use super::render::{self, Rendered, Resource};
use super::tokens::Counted;
use super::{own, Extra, Leaves, LimitRow, TokenRow};
use crate::engine::{internal, store_err, Engine};
use chrono::{DateTime, Local, Utc};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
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
const FOLD_EVERY: Duration = Duration::from_secs(10);
/// Of a request.
const MOST_BYTES: usize = 1_000_000;
/// Of an answer's body that is read.
const MOST_ANSWER_BYTES: usize = 64 * 1024;
/// Of the collector's text that is shown.
const MOST_TEXT: usize = 200;

const PATH: &str = "/v1/metrics";
const NOT_ALLOWED: &str = "Use https, or http to this computer.";

/// What the sender remembers for the apps: the last send and answer, and the client.
#[derive(Default)]
pub(crate) struct SenderState {
    client: OnceLock<reqwest::Client>,
    told: Mutex<Told>,
}

#[derive(Default, Clone)]
struct Told {
    /// None: nothing was refused yet.
    state: Option<&'static str>,
    problem: Option<String>,
    last_sent_at: Option<DateTime<Utc>>,
    last_answer: Option<String>,
    figures: u32,
    without_names: bool,
    next_try_at: Option<DateTime<Utc>>,
    /// The token totals as of the last send.
    rows: Vec<TokenRow>,
    /// The switch was off since tokens were last counted: what grew since is not sent.
    past_skipped: bool,
}

impl SenderState {
    fn told<T>(&self, with: impl FnOnce(&mut Told) -> T) -> T {
        with(&mut self.told.lock().unwrap())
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
            let mut text = plain(&message_of(body));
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
    Some(wait.min(SLOWEST))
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
    let text = plain(text.unwrap_or_default());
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

/// A collector's text as it may be shown: no control characters, and not long.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MOST_TEXT)
        .collect()
}

/// The client for the collector: 10 seconds, no redirect, no proxy.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("switchyard")
        .timeout(ANSWER_LIMIT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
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

/// What Core finds of each tool's own telemetry, after the owner's overrule.
async fn findings(
    engine: &Engine,
    settings: &TelemetrySettings,
) -> Result<Vec<(AgentKind, own::Finding)>, RpcError> {
    let engine = engine.arc();
    let overrules = settings.own.clone();
    off_thread(move || {
        let env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        let [claude, codex] = own::look(&engine.cfg.home, &engine.cfg.programs, &env);
        vec![
            (
                AgentKind::Claude,
                own::decide(AgentKind::Claude, claude, &overrules.claude),
            ),
            (
                AgentKind::Codex,
                own::decide(AgentKind::Codex, codex, &overrules.codex),
            ),
        ]
    })
    .await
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

/// The request with the figures of `now`.
async fn request(
    engine: &Engine,
    settings: &TelemetrySettings,
    now: DateTime<Utc>,
    sessions: &[Session],
    tokens: Vec<TokenRow>,
    installation_id: String,
) -> Result<(Rendered, bool), RpcError> {
    let alive: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    let copy = engine.telemetry.recorder.copy(now, &alive);
    let extra = Extra {
        tokens,
        limits: limit_rows(engine).await,
    };
    let leaves: BTreeMap<AgentKind, Leaves> = findings(engine, settings)
        .await?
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
    Ok(render::render_within(
        &copy,
        &extra,
        &settings.names,
        &leaves,
        &resource,
        MOST_BYTES,
    ))
}

/// Adds `more` to the rows of the same tool and model.
fn add_rows(mut rows: Vec<TokenRow>, more: &[TokenRow]) -> Vec<TokenRow> {
    for row in more {
        let same = |r: &&mut TokenRow| r.agent == row.agent && r.model == row.model;
        match rows.iter_mut().find(same) {
            Some(to) => {
                to.since = to.since.min(row.since);
                to.input += row.input;
                to.output += row.output;
                to.cache_read += row.cache_read;
                to.cache_write += row.cache_write;
                to.cost_usd += row.cost_usd;
            }
            None => rows.push(row.clone()),
        }
    }
    rows
}

/// What the sender counts tokens with. It is its alone.
///
/// Switching on counts from that moment, but a start of Core with the switch on counts what grew
/// meanwhile. So only a switch that was seen off skips the past.
#[derive(Default)]
struct Tally {
    counted: Option<Counted>,
    /// The totals from before the switch went off: they never go down while Core runs.
    carried: Vec<TokenRow>,
    /// The totals as of the last count.
    rows: Vec<TokenRow>,
    skip_past: bool,
}

impl Tally {
    fn switched_off(&mut self) {
        if self.counted.take().is_some() {
            self.carried = self.rows.clone();
        }
        self.skip_past = true;
    }
}

/// The growth of the store's totals since the last look, counted and saved. Gives the totals
/// and the installation's id; runs off the async threads.
fn count(
    mut tally: Tally,
    data_dir: PathBuf,
    engine: &Engine,
    sessions: &[Session],
    now: DateTime<Utc>,
) -> (Tally, Option<String>) {
    let totals = match engine.store.usage_by_agent_and_model() {
        Ok(totals) => totals,
        Err(e) => {
            // Not grown with nothing: that would forget what was counted.
            tracing::warn!("telemetry: the usage was not read: {e}");
            return (tally, None);
        }
    };
    let kinds: HashMap<String, AgentKind> =
        sessions.iter().map(|s| (s.id.clone(), s.agent)).collect();
    if tally.skip_past {
        // What grew while the switch was off is noted as counted and given to nobody.
        let mut past = Counted::load(&data_dir);
        past.installation_id();
        past.grow(&totals, &kinds, now);
        if let Err(e) = past.save() {
            tracing::warn!("telemetry.json not saved: {e}");
            return (tally, None);
        }
        tally.skip_past = false;
    }
    let counted = tally
        .counted
        .get_or_insert_with(|| Counted::load(&data_dir));
    let id = counted.installation_id();
    let grown = counted.grow(&totals, &kinds, now);
    if let Err(e) = counted.save() {
        tracing::warn!("telemetry.json not saved: {e}");
    }
    tally.rows = add_rows(tally.carried.clone(), &grown);
    (tally, Some(id))
}

/// What the loop keeps from tick to tick.
#[derive(Default)]
struct Sender {
    settings: Option<TelemetrySettings>,
    failures: u32,
    next: Option<DateTime<Utc>>,
    folded_at: Option<DateTime<Utc>>,
    tally: Tally,
}

impl Sender {
    async fn tick(&mut self, engine: &Arc<Engine>) {
        // A setting that cannot be read now is not taken for "off".
        let Ok(stored) = engine.store.get_settings() else {
            return;
        };
        let settings = stored.unwrap_or_default().telemetry;
        let told = &engine.telemetry.sender;
        let now = engine.now();
        if self.settings.as_ref() != Some(&settings) {
            // The pace and the problem were the old setting's.
            self.failures = 0;
            self.next = None;
            told.told(|t| {
                t.state = None;
                t.problem = None;
                t.next_try_at = None;
            });
            self.settings = Some(settings.clone());
        }
        if !settings.on {
            self.tally.switched_off();
            told.told(|t| t.past_skipped = true);
            self.fold(engine, now);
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
    fn fold(&mut self, engine: &Engine, now: DateTime<Utc>) {
        if self
            .folded_at
            .is_some_and(|at| (now - at).to_std().is_ok_and(|past| past < FOLD_EVERY))
        {
            return;
        }
        // Without the list every agent would be taken for removed.
        let Ok(sessions) = engine.store.list_sessions() else {
            return;
        };
        let alive: Vec<String> = sessions.into_iter().map(|s| s.id).collect();
        engine.telemetry.recorder.copy(now, &alive);
        self.folded_at = Some(now);
    }

    async fn send(
        &mut self,
        engine: &Arc<Engine>,
        settings: &TelemetrySettings,
        now: DateTime<Utc>,
    ) {
        // The status says so by itself; nothing is counted or connected to.
        let Some(url) = metrics_url(&settings.endpoint) else {
            self.next = Some(now + PERIOD);
            return;
        };
        let sessions = match engine.store.list_sessions() {
            Ok(sessions) => sessions,
            Err(e) => {
                tracing::warn!("telemetry: the agents were not read: {e}");
                return;
            }
        };
        let tally = std::mem::take(&mut self.tally);
        let counter = engine.clone();
        let counted = off_thread(move || {
            let data_dir = counter.cfg.data_dir.clone();
            let (tally, id) = count(tally, data_dir, &counter, &sessions, now);
            (tally, id, sessions)
        })
        .await;
        let Ok((tally, id, sessions)) = counted else {
            // Counted anew from the file; the totals of this run begin again.
            return;
        };
        self.tally = tally;
        let state = &engine.telemetry.sender;
        state.told(|t| {
            t.rows = self.tally.rows.clone();
            t.past_skipped = self.tally.skip_past;
        });
        let Some(id) = id else {
            self.next = Some(now + PERIOD);
            return;
        };
        let rows = self.tally.rows.clone();
        let (rendered, without_names) =
            match request(engine, settings, now, &sessions, rows, id).await {
                Ok(built) => built,
                Err(e) => {
                    tracing::warn!("telemetry: the request was not built: {}", e.message);
                    self.next = Some(now + PERIOD);
                    return;
                }
            };
        let figures = rendered.figures;
        let answer = post(engine, url, rendered.body).await;
        let answered = engine.now();
        let outcome = outcome(
            answer.status,
            answer.retry_after.as_deref(),
            &answer.body,
            answered,
            pace(self.failures + 1),
            figures,
        );
        let next_try = if outcome.state == STATE_OK {
            self.failures = 0;
            self.next = Some(now + PERIOD);
            None
        } else {
            self.failures = self.failures.saturating_add(1);
            self.next = Some(answered + outcome.wait.unwrap_or(pace(self.failures)));
            self.next
        };
        state.told(|t| {
            if answer.status != 0 {
                t.last_sent_at = Some(answered);
                t.last_answer = Some(answer.status.to_string());
                t.figures = figures;
                t.without_names = without_names;
            }
            t.state = Some(outcome.state);
            t.problem = outcome.problem;
            t.next_try_at = next_try;
        });
    }
}

/// Sends while the switch is on. The recorder only knows what `emit_session` told it, so this
/// also has to tell it of the stored agents once, at the start.
pub(in crate::engine) async fn send_loop(engine: Arc<Engine>) {
    match engine.store.list_sessions() {
        Ok(sessions) => {
            for session in sessions {
                let shown = engine.shown(session);
                engine.telemetry.recorder.observe(&shown, engine.now());
            }
        }
        Err(e) => tracing::warn!("telemetry: the agents were not read: {e}"),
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
    let tools = findings(engine, &settings)
        .await?
        .into_iter()
        .map(|(agent, found)| tool(agent, found))
        .collect();
    let told = engine.telemetry.sender.told(|t| t.clone());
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
    let now = engine.now();
    let sessions = engine.store.list_sessions().map_err(store_err)?;
    let (mut rows, past_skipped) = engine
        .telemetry
        .sender
        .told(|t| (t.rows.clone(), t.past_skipped));
    // What grew since the last send is sent next, unless the switch was off meanwhile.
    let growing = settings.on && !past_skipped;
    let reader = engine.arc();
    let (grown, id, sessions) = off_thread(move || {
        // A second reading of the file, which is never saved: the sender's stays as it is.
        let mut counted = Counted::load(&reader.cfg.data_dir);
        let id = counted.installation_id();
        let totals = growing.then(|| reader.store.usage_by_agent_and_model());
        let grown = totals.and_then(Result::ok).map(|totals| {
            let kinds = sessions.iter().map(|s| (s.id.clone(), s.agent)).collect();
            counted.grow(&totals, &kinds, now)
        });
        (grown.unwrap_or_default(), id, sessions)
    })
    .await?;
    rows = add_rows(rows, &grown);
    let (rendered, _) = request(engine, &settings, now, &sessions, rows, id).await?;
    Ok(TelemetryPreview {
        path: PATH.into(),
        body: rendered.body,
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
            None => format!("{} {}", answer.status, plain(&answer.body)),
        },
    }
}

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
        assert_eq!(wait("30"), Some(30));
        assert_eq!(wait("86400"), Some(600));
        assert_eq!(wait("Sat, 26 Dec 2026 14:08:00 GMT"), Some(180));
        assert_eq!(wait("Sat, 26 Dec 2026 14:00:00 GMT"), Some(0));
        assert_eq!(wait("soon"), None);
        let later = answered(429, Some("300"), "").problem.unwrap();
        assert!(later.contains(&clock(now() + Duration::from_secs(300))));
    }

    fn row(since: DateTime<Utc>, model: &str, input: u64) -> TokenRow {
        TokenRow {
            since,
            agent: AgentKind::Claude,
            model: model.into(),
            input,
            output: 1,
            cache_read: 0,
            cache_write: 0,
            cost_usd: 0.5,
        }
    }

    #[test]
    fn a_switch_off_keeps_the_totals_and_skips_what_grows_after() {
        // A start of Core with the switch on skips nothing: the file's growth counts.
        assert!(!Tally::default().skip_past);
        let mut tally = Tally {
            counted: Some(Counted::default()),
            rows: vec![row(now(), "a", 10)],
            ..Default::default()
        };
        tally.switched_off();
        tally.switched_off();
        assert!(tally.skip_past && tally.counted.is_none());
        assert_eq!(tally.carried, tally.rows);

        let later = now() + PERIOD;
        let sum = add_rows(tally.carried, &[row(later, "a", 5), row(later, "b", 2)]);
        assert_eq!(sum.len(), 2);
        assert_eq!(
            (sum[0].since, sum[0].input, sum[0].output, sum[0].cost_usd),
            (now(), 15, 2, 1.0)
        );
        assert_eq!(sum[1], row(later, "b", 2));
    }
}
