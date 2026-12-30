//! Yumdrake intake: failed deploy runs, and what a later run does to them.
//! Every text of a run comes from outside and is plain text, never Markdown.

use crate::error::IntakeError;
use crate::http::{
    percent_encode, send_checked, HttpClient, HttpRequest, HttpResponse, RetryPolicy,
};
use crate::source::{ensure_kind, truncate_title, Source, Token};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::model::{
    ItemChip, ItemDetail, ItemFact, ItemLink, ItemSection, SourceItem, SourceKind, Tone,
};

pub(crate) const SERVICE: &str = "yumdrake";
/// The states of a run that make it the owner's business.
pub const FAILED_STATES: [&str; 3] = ["failed", "partially_succeeded", "needs_reconciliation"];
const HANDOFF_WAIT: Duration = Duration::from_secs(10);
/// The `HandoffGap::Failed` of a server that stayed silent.
pub(crate) const NO_ANSWER: &str = "no answer in time";
const LONGEST_NAME: usize = 200;
const LONGEST_DETAIL: usize = 1000;
pub(crate) const FAILURES_SHOWN: usize = 50;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Run {
    pub number: i64,
    /// "deploy" or "restore".
    pub kind: String,
    pub job_id: String,
    /// The number the server files the job under; 0 when it names none.
    pub job_source_id: i64,
    pub job_name: String,
    pub environment: String,
    pub state: String,
    /// 0 when it names nobody.
    pub requested_by: i64,
    pub requested_by_name: String,
    pub via: String,
    pub schedule_name: String,
    pub trigger_name: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub state_changed_at: Option<DateTime<Utc>>,
    pub services: Vec<RunService>,
    pub failures: Vec<RunFailure>,
}

impl Run {
    /// When it came to the state it is in, as far as is known.
    pub fn ended(&self) -> DateTime<Utc> {
        self.finished_at
            .or(self.state_changed_at)
            .unwrap_or(self.created_at)
    }

    /// The person who started it, for a run that is not the owner's.
    fn person(&self) -> &str {
        match self.requested_by_name.as_str() {
            "" => "somebody else",
            name => name,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunService {
    pub service: String,
    pub version: String,
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFailure {
    pub step: String,
    pub service: String,
    pub short: String,
    pub detail: String,
}

/// Why there is no handoff of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoffGap {
    /// The server is older than handoffs.
    NotKnown,
    /// The feature is off.
    Off,
    Failed(String),
}

/// Whether `later` leaves nothing to do about the failed run `earlier`, which `person` started
/// (0: nobody is named).
pub fn settles(later: &Run, earlier: &Run, person: i64) -> bool {
    let succeeded = later.state == "succeeded";
    let own = person > 0 && later.requested_by == person;
    if later.kind != "deploy"
        || later.number <= earlier.number
        || later.job_id != earlier.job_id
        || later.environment != earlier.environment
    {
        return false;
    }
    let unfinished: Vec<&RunService> = earlier
        .services
        .iter()
        .filter(|service| service.state != "succeeded")
        .collect();
    // Without one, nothing says what a later run would have to cover.
    if unfinished.is_empty() {
        return succeeded && own;
    }
    let covers = unfinished
        .iter()
        .all(|service| later.services.iter().any(|l| l.service == service.service));
    // A newer failure of the same person takes the older one's place in the Inbox. One that needs
    // reconciliation may still end as cancelled, with nothing deployed, so it hides nothing yet.
    let failed = matches!(later.state.as_str(), "failed" | "partially_succeeded");
    covers && (succeeded || (own && failed))
}

/// `HOST[:PORT]/USER ID/RUN NUMBER`.
pub fn external_id(server: &str, user_id: i64, number: i64) -> String {
    format!("{}/{user_id}/{number}", host_of(server))
}

pub fn parse_external_id(external_id: &str) -> Option<(String, i64, i64)> {
    let mut parts = external_id.split('/');
    let host = parts.next().filter(|host| !host.is_empty())?;
    let user_id = parts.next()?.parse().ok()?;
    let number = parts.next()?.parse().ok()?;
    parts
        .next()
        .is_none()
        .then(|| (host.to_string(), user_id, number))
}

pub(crate) fn host_of(server: &str) -> &str {
    let server = server.trim_end_matches('/');
    server.split_once("://").map_or(server, |(_, host)| host)
}

/// Takes the token out of every answer as it arrives: a reason made from it is cut to a length,
/// and part of a token is not found again. A refusal that is not in Yumdrake's words, such as a
/// gateway's, is emptied, so that no reason is read from it.
struct Scrubbed {
    client: Arc<dyn HttpClient>,
    token: Token,
}

#[async_trait]
impl HttpClient for Scrubbed {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        let mut response = self.client.send(request).await?;
        let body = String::from_utf8_lossy(&response.body);
        let own = (200..300).contains(&response.status)
            || serde_json::from_str::<Value>(&body)
                .is_ok_and(|body| body["error"]["message"].is_string());
        response.body = match own {
            true => crate::check::scrubbed(&body, &self.token).into_bytes(),
            false => Vec::new(),
        };
        Ok(response)
    }
}

pub struct YumdrakeSource {
    client: Scrubbed,
    /// Empty when the server is not one a token may be sent to.
    server: String,
    user_id: i64,
    token: Token,
    retry: RetryPolicy,
}

impl YumdrakeSource {
    pub fn new(client: Arc<dyn HttpClient>, server: &str, user_id: i64, token: Token) -> Self {
        Self {
            client: Scrubbed {
                client,
                token: token.clone(),
            },
            server: crate::check::yumdrake_server(server).unwrap_or_default(),
            user_id,
            token,
            retry: RetryPolicy::default(),
        }
    }

    /// The JSON at `path`.
    async fn get(&self, path: &str) -> Result<Value, IntakeError> {
        if self.server.is_empty() {
            return Err(IntakeError::Config(
                "the Yumdrake server's address has to start with https://".into(),
            ));
        }
        let request = HttpRequest::get(format!("{}{path}", self.server))
            .header("Authorization", format!("Bearer {}", self.token.expose()))
            .header("Accept", "application/json");
        let response = send_checked(&self.client, SERVICE, request, &self.retry).await?;
        response.parse_json(SERVICE)
    }

    /// The runs of everybody that were made in the last 7 days and are in one of `states`.
    pub async fn runs(&self, states: &[&str]) -> Result<Vec<Run>, IntakeError> {
        let states: String = states.iter().map(|s| format!("&state={s}")).collect();
        self.pages(&states, 0).await
    }

    /// The succeeded runs of one job and environment that may be later than the run `after`.
    pub async fn successes(
        &self,
        job_source_id: i64,
        environment: &str,
        after: i64,
    ) -> Result<Vec<Run>, IntakeError> {
        let mut filter = "&state=succeeded".to_string();
        if job_source_id > 0 {
            filter.push_str(&format!("&job={job_source_id}"));
        }
        filter.push_str(&format!("&environment={}", percent_encode(environment)));
        self.pages(&filter, after).await
    }

    /// The pages of a list, newest first, until one reaches the run `after`.
    async fn pages(&self, filter: &str, after: i64) -> Result<Vec<Run>, IntakeError> {
        let first = format!("/api/v1/runs?since=7d&limit=100{filter}");
        let mut runs = Vec::new();
        let mut before: Option<i64> = None;
        loop {
            let path = match before {
                Some(before) => format!("{first}&before={before}"),
                None => first.clone(),
            };
            let page = self.get(&path).await?;
            let rows = page["runs"]
                .as_array()
                .ok_or_else(|| not_understood("no list of runs"))?;
            runs.extend(rows.iter().filter_map(read_run));
            // Each page is older than the one before it, or the reading would never end.
            match page["next_before"].as_i64() {
                Some(next) if next > after && before.is_none_or(|before| next < before) => {
                    before = Some(next)
                }
                _ => return Ok(runs),
            }
        }
    }

    pub async fn run(&self, number: i64) -> Result<Run, IntakeError> {
        let found = self.get(&format!("/api/v1/runs/{number}")).await?;
        read_run(&found).ok_or_else(|| not_understood("not a run"))
    }

    /// The run as Yumdrake hands it to an AI, under the data policy of its environment.
    pub async fn handoff(&self, number: i64) -> Result<String, HandoffGap> {
        let path = format!("/api/v1/runs/{number}/handoff");
        let answer = tokio::time::timeout(HANDOFF_WAIT, self.get(&path))
            .await
            .map_err(|_| HandoffGap::Failed(NO_ANSWER.into()))?;
        let found =
            answer.map_err(|error| match error {
                IntakeError::Status { status: 404, .. }
                | IntakeError::Refused { status: 404, .. } => HandoffGap::NotKnown,
                IntakeError::Status { status: 403, .. }
                | IntakeError::Refused { status: 403, .. } => HandoffGap::Off,
                other => HandoffGap::Failed(other.to_string()),
            })?;
        match found["prompt"].as_str() {
            Some(prompt) if !prompt.is_empty() => Ok(prompt.into()),
            _ => Err(HandoffGap::Failed("the answer holds no text".into())),
        }
    }

    fn url(&self, number: i64) -> String {
        format!("{}/runs/{number}", self.server)
    }

    /// Whose login it is.
    pub fn user_id(&self) -> i64 {
        self.user_id
    }

    /// The number of the run `item` is about, when the item is of this server and user.
    pub fn number_of(&self, item: &SourceItem) -> Option<i64> {
        parse_external_id(&item.external_id)
            .filter(|(host, user, _)| host == host_of(&self.server) && *user == self.user_id)
            .map(|(_, _, number)| number)
    }

    fn is_own(&self, run: &Run) -> bool {
        self.user_id > 0 && run.requested_by == self.user_id
    }

    /// The item of a run, with what a row of the list shows of it.
    pub fn item(&self, run: &Run) -> SourceItem {
        let external_id = external_id(&self.server, self.user_id, run.number);
        let job = match run.job_name.as_str() {
            "" => &run.job_id,
            name => name,
        };
        SourceItem {
            id: format!("{SERVICE}:{external_id}"),
            source: SourceKind::Yumdrake,
            external_id,
            url: self.url(run.number),
            title: format!("{job}, {}", run.environment),
            body: String::new(),
            status: run.state.clone(),
            seen: false,
            dismissed: false,
            changes: Vec::new(),
            session_id: None,
            updated_at: run.finished_at.unwrap_or(run.created_at),
            detail: Some(summary(run, self.is_own(run))),
        }
    }
}

#[async_trait]
impl Source for YumdrakeSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Yumdrake
    }

    /// The owner's own runs. Core does not ask this way: which runs of others belong in the
    /// Inbox depends on its settings and on what is stored.
    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let runs = self.runs(&FAILED_STATES).await?;
        let own = runs.iter().filter(|run| self.is_own(run));
        Ok(own.map(|run| self.item(run)).collect())
    }

    async fn detail(&self, item: &SourceItem) -> Result<SourceItem, IntakeError> {
        ensure_kind(item, SourceKind::Yumdrake)?;
        let number = self.number_of(item).ok_or_else(|| {
            IntakeError::Invalid(format!("item {} is of another Yumdrake login", item.id))
        })?;
        let run = self.run(number).await?;
        if run.number != number {
            return Err(not_understood("it is not the run that was asked for"));
        }
        let found = self.item(&run);
        let mut detail = summary(&run, self.is_own(&run));
        detail.facts = facts(&run, self.is_own(&run));
        detail.sections = failed(&run).into_iter().collect();
        // So that a later poll, which brings the summary only, keeps what was read.
        detail.fetched_at = Some(Utc::now());
        Ok(SourceItem {
            title: found.title,
            updated_at: found.updated_at,
            detail: Some(detail),
            ..item.clone()
        })
    }

    async fn comment(&self, _item: &SourceItem, _body: &str) -> Result<(), IntakeError> {
        Err(IntakeError::Declined(
            "A Yumdrake run takes no comments.".into(),
        ))
    }
}

fn not_understood(message: &str) -> IntakeError {
    IntakeError::BadResponse {
        service: SERVICE,
        message: message.into(),
    }
}

/// A name or a short reason: one line, cut.
fn line(value: &Value) -> String {
    let text = value.as_str().unwrap_or("").replace(char::is_control, " ");
    truncate_title(&text, LONGEST_NAME)
}

fn long(value: &Value) -> String {
    let text = value.as_str().unwrap_or("");
    let kept = text.chars().filter(|c| *c == '\n' || !c.is_control());
    kept.take(LONGEST_DETAIL).collect()
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(time.with_timezone(&Utc))
}

/// A row of the list or a run read by its number.
fn read_run(found: &Value) -> Option<Run> {
    let each = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let services = match found["services"].as_array() {
        Some(services) => services
            .iter()
            .map(|service| RunService {
                service: line(&service["service"]),
                version: line(&service["version"]),
                state: line(&service["state"]),
            })
            .collect(),
        None => services_of_legs(found),
    };
    let failures = each(&found["summary"]["failures"])
        .iter()
        .map(|failure| RunFailure {
            step: line(&failure["step"]),
            service: line(&failure["service"]),
            short: line(&failure["short"]),
            detail: long(&failure["detail"]),
        })
        .collect();
    Some(Run {
        number: found["id"].as_i64()?,
        kind: line(&found["kind"]),
        job_id: line(&found["job_id"]),
        job_source_id: found["job_source_id"].as_i64().unwrap_or(0),
        job_name: line(&found["job_name"]),
        environment: line(&found["environment"]),
        state: line(&found["state"]),
        requested_by: found["requested_by"].as_i64().unwrap_or(0),
        requested_by_name: line(&found["requested_by_name"]),
        via: line(&found["via"]),
        schedule_name: line(&found["schedule_name"]),
        trigger_name: line(&found["trigger_name"]),
        created_at: time(&found["created_at"]).unwrap_or_default(),
        started_at: time(&found["started_at"]),
        finished_at: time(&found["finished_at"]),
        state_changed_at: time(&found["state_changed_at"]),
        services,
        failures,
    })
}

/// A run read by its number lists legs, not services. The services and their states are made
/// from them as Yumdrake makes those of its list: legs of the steps that run after the others
/// are not counted, and a failure that the step allows is none.
fn services_of_legs(found: &Value) -> Vec<RunService> {
    let steps = found["steps"].as_array().into_iter().flatten();
    let afterwards: Vec<&Value> = steps
        .filter(|step| !matches!(step["phase"].as_str(), None | Some("" | "run")))
        .map(|step| &step["id"])
        .collect();
    let mut services: Vec<RunService> = Vec::new();
    for leg in found["legs"].as_array().into_iter().flatten() {
        let name = line(&leg["service"]);
        if leg["kind"] != "step" || name.is_empty() || afterwards.contains(&&leg["step_id"]) {
            continue;
        }
        let state = match line(&leg["state"]) {
            state if state == "failed" && leg["allowed"] == true => "succeeded".into(),
            state => state,
        };
        match services.iter_mut().find(|s| s.service == name) {
            Some(service) => {
                if service.version.is_empty() {
                    service.version = line(&leg["version"]);
                }
                if rank(&state) > rank(&service.state) {
                    service.state = state;
                }
            }
            None => services.push(RunService {
                service: name,
                version: line(&leg["version"]),
                state,
            }),
        }
    }
    services
}

/// Which state of its legs stands for a service: the worst.
fn rank(state: &str) -> u8 {
    match state {
        "failed" => 3,
        "unknown" => 2,
        "succeeded" => 0,
        _ => 1,
    }
}

/// The versions of a run, each once.
pub(crate) fn versions(run: &Run) -> Vec<&str> {
    let mut versions: Vec<&str> = Vec::new();
    for service in &run.services {
        let version = service.version.as_str();
        if !version.is_empty() && !versions.contains(&version) {
            versions.push(version);
        }
    }
    versions
}

fn chip(run: &Run) -> ItemChip {
    let (text, tone) = match run.state.as_str() {
        "failed" => ("Failed", Tone::Bad),
        "partially_succeeded" => ("Partly failed", Tone::Bad),
        "needs_reconciliation" => ("Needs reconciliation", Tone::Attention),
        "succeeded" => ("Succeeded", Tone::Good),
        "cancelled" => ("Cancelled", Tone::Neutral),
        other => (other, Tone::Neutral),
    };
    let done = run.services.iter().filter(|s| s.state == "succeeded");
    let text = match (done.count(), run.services.len()) {
        (_, 0) => text.to_string(),
        (done, all) => format!("{text}, {done} of {all}"),
    };
    ItemChip { text, tone }
}

/// What is shown of a run before it is opened.
fn summary(run: &Run, own: bool) -> ItemDetail {
    let kind = if run.kind == "restore" {
        "Restore"
    } else {
        "Deploy"
    };
    let how = match run.via.as_str() {
        "web" => " on the web",
        "cli" => " from the CLI",
        "schedule" => " by a schedule",
        "trigger" => " by a trigger",
        "assistant" => " through the assistant",
        "run-job" => " by another run",
        _ => "",
    };
    let who = if own { "you" } else { run.person() };
    let mut parts = vec![
        format!("Run {}", run.number),
        format!("started by {who}{how}"),
    ];
    match versions(run)[..] {
        [] => {}
        [one] => parts.push(format!("version {one}")),
        ref several => parts.push(format!("versions {}", several.join(", "))),
    }
    let mut chips = vec![chip(run)];
    if !own {
        chips.push(ItemChip {
            text: run.person().into(),
            tone: Tone::Neutral,
        });
    }
    ItemDetail {
        type_label: kind.into(),
        subtitle: Some(parts.join(" · ")),
        chips,
        ..Default::default()
    }
}

fn facts(run: &Run, own: bool) -> Vec<ItemFact> {
    let at = |time: DateTime<Utc>| time.format("%-d %b %Y, %H:%M UTC").to_string();
    let via = match run.via.as_str() {
        "web" => "Web",
        "cli" => "CLI",
        "schedule" => "Schedule",
        "trigger" => "Trigger",
        "assistant" => "Assistant",
        "run-job" => "Another run",
        other => other,
    };
    let started_by = match (own, via) {
        (true, via) => via.to_string(),
        (false, "") => run.person().to_string(),
        (false, via) => format!("{}, {via}", run.person()),
    };
    let all = [
        ("Run", run.number.to_string()),
        ("Environment", run.environment.clone()),
        ("Versions", versions(run).join(", ")),
        ("Started by", started_by),
        ("Schedule", run.schedule_name.clone()),
        ("Trigger", run.trigger_name.clone()),
        match run.started_at {
            Some(started) => ("Started", at(started)),
            None => ("Created", at(run.created_at)),
        },
        ("Finished", run.finished_at.map(at).unwrap_or_default()),
    ];
    all.into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(label, text)| ItemFact {
            label: label.into(),
            text,
        })
        .collect()
}

/// A row for each failure, and one below it for its detail. Rows are plain text, where the
/// other contents of a section are Markdown.
fn failed(run: &Run) -> Option<ItemSection> {
    let mut rows = Vec::new();
    for failure in run.failures.iter().take(FAILURES_SHOWN) {
        let place = [failure.step.as_str(), failure.service.as_str()];
        let place: Vec<&str> = place.into_iter().filter(|p| !p.is_empty()).collect();
        rows.push(ItemLink {
            key: Some(place.join(" / ")),
            title: failure.short.clone(),
            ..Default::default()
        });
        let detail: Vec<&str> = failure.detail.split_whitespace().collect();
        if !detail.is_empty() {
            rows.push(ItemLink {
                title: detail.join(" "),
                ..Default::default()
            });
        }
    }
    let more = run.failures.len().saturating_sub(FAILURES_SHOWN);
    (!rows.is_empty()).then(|| ItemSection {
        title: "What failed".into(),
        links: rows,
        note: (more > 0).then(|| format!("{more} more are in Yumdrake")),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpResponse};
    use serde_json::{json, Value};

    const TOKEN: &str = "ymd_made_up_token";
    const SERVER: &str = "https://yum.example.com";

    fn source(fake: &Arc<FakeHttp>) -> YumdrakeSource {
        YumdrakeSource::new(fake.clone(), SERVER, 2, Token::new(TOKEN))
    }

    fn row(number: i64, user: i64, state: &str) -> Value {
        json!({"id": number, "kind": "deploy", "job_id": "deploy-backends",
            "job_name": "Deploy backends", "environment": "staging", "state": state,
            "requested_by": user, "via": "web", "created_at": "2026-12-25T10:00:00Z",
            "finished_at": "2026-12-25T10:05:00Z", "a_new_field": true,
            "services": [
                {"service": "api", "version": "1.4.2", "state": "succeeded"},
                {"service": "web", "version": "1.4.2", "state": "succeeded"},
                {"service": "mail", "version": "1.4.2", "state": "succeeded"},
                {"service": "orders", "version": "1.4.2", "state": "failed"}],
            "summary": {"counts": {}, "failures": [
                {"leg_id": 1, "service": "orders", "step": "roll-backends", "kind": "step",
                 "state": "failed", "short": "tasks keep *stopping*, exit code 1",
                 "detail": "missing variable PAYMENTS_URL"}]}})
    }

    fn page(rows: Vec<Value>, next: Option<i64>) -> HttpResponse {
        HttpResponse::json(200, &json!({"runs": rows, "next_before": next}))
    }

    fn run(number: i64) -> Run {
        Run {
            number,
            kind: "deploy".into(),
            job_id: "deploy-backends".into(),
            environment: "staging".into(),
            state: "failed".into(),
            requested_by: 2,
            ..Run::default()
        }
    }

    fn with(mut run: Run, state: &str, user: i64, services: &[(&str, &str)]) -> Run {
        run.state = state.into();
        run.requested_by = user;
        run.services = services
            .iter()
            .map(|(service, state)| RunService {
                service: service.to_string(),
                version: "1".into(),
                state: state.to_string(),
            })
            .collect();
        run
    }

    #[tokio::test]
    async fn only_the_owners_failed_runs_are_items() {
        let fake = Arc::new(FakeHttp::new(|_| {
            page(
                vec![
                    row(6, 1, "failed"),
                    row(5, 2, "failed"),
                    row(4, 2, "partially_succeeded"),
                    row(3, 1, "needs_reconciliation"),
                    row(2, 2, "needs_reconciliation"),
                ],
                None,
            )
        }));
        let items = source(&fake).poll().await.unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "yum.example.com/2/5",
                "yum.example.com/2/4",
                "yum.example.com/2/2"
            ]
        );
        let requests = fake.requests();
        assert_eq!(requests.len(), 1);
        let (path, query) = requests[0].url.split_once('?').unwrap();
        assert_eq!(path, "https://yum.example.com/api/v1/runs");
        let mut query: Vec<&str> = query.split('&').collect();
        query.sort_unstable();
        assert_eq!(
            query,
            [
                "limit=100",
                "since=7d",
                "state=failed",
                "state=needs_reconciliation",
                "state=partially_succeeded"
            ]
        );
    }

    #[tokio::test]
    async fn every_page_is_read() {
        let fake = Arc::new(FakeHttp::new(|request| {
            match request.url.contains("before=51") {
                false => page(
                    (51..151).rev().map(|n| row(n, 1, "failed")).collect(),
                    Some(51),
                ),
                true => page(vec![row(7, 2, "failed")], None),
            }
        }));
        let items = source(&fake).poll().await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].external_id, "yum.example.com/2/7");
        assert_eq!(fake.requests().len(), 2);
    }

    #[tokio::test]
    async fn a_page_that_points_back_to_itself_ends_the_reading() {
        let fake = Arc::new(FakeHttp::new(|_| page(vec![row(9, 2, "failed")], Some(9))));
        let runs = source(&fake).runs(&["failed"]).await.unwrap();
        assert_eq!((runs.len(), fake.requests().len()), (2, 2));
    }

    #[tokio::test]
    async fn successes_are_read_of_one_job_and_environment_down_to_the_open_run() {
        let fake = Arc::new(FakeHttp::new(|request| {
            match request.url.contains("before=") {
                false => page(vec![row(30, 1, "succeeded")], Some(30)),
                true => page(
                    vec![row(20, 1, "succeeded"), row(8, 1, "succeeded")],
                    Some(8),
                ),
            }
        }));
        let runs = source(&fake).successes(3, "qa & eu", 10).await.unwrap();
        assert_eq!(runs.len(), 3);
        let requests = fake.requests();
        assert_eq!(requests.len(), 2, "no page below the open run");
        assert_eq!(
            requests[0].url,
            "https://yum.example.com/api/v1/runs?since=7d&limit=100&state=succeeded\
             &job=3&environment=qa%20%26%20eu"
        );
    }

    #[tokio::test]
    async fn an_answer_that_is_not_yumdrakes_is_an_error() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"hello": "world"}))
        }));
        let error = source(&fake).poll().await.unwrap_err();
        assert!(matches!(error, IntakeError::BadResponse { .. }), "{error}");
    }

    #[tokio::test]
    async fn an_item_shows_the_run() {
        let mut restore = row(13, 2, "needs_reconciliation");
        restore["kind"] = json!("restore");
        restore["job_name"] = json!("");
        restore["services"] = json!([]);
        let rows = vec![row(12, 2, "failed"), restore];
        let fake = Arc::new(FakeHttp::new(move |_| page(rows.clone(), None)));
        let items = source(&fake).poll().await.unwrap();
        let item = &items[0];
        assert_eq!(item.title, "Deploy backends, staging");
        assert_eq!(item.source, SourceKind::Yumdrake);
        assert_eq!(item.external_id, "yum.example.com/2/12");
        assert_eq!(item.id, "yumdrake:yum.example.com/2/12");
        assert_eq!(item.url, "https://yum.example.com/runs/12");
        assert_eq!(item.status, "failed");
        assert!(!item.body.contains("PAYMENTS_URL"));
        let detail = item.detail.as_ref().unwrap();
        assert_eq!(detail.type_label, "Deploy");
        assert_eq!(
            detail.subtitle.as_deref(),
            Some("Run 12 · started by you on the web · version 1.4.2")
        );
        assert_eq!(detail.chips[0].text, "Failed, 3 of 4");
        assert_eq!(detail.chips[0].tone, Tone::Bad);
        let other = items[1].detail.as_ref().unwrap();
        assert_eq!(other.type_label, "Restore");
        assert_eq!(other.chips[0].text, "Needs reconciliation");
        assert_eq!(items[1].title, "deploy-backends, staging");
    }

    #[tokio::test]
    async fn opening_reads_what_failed() {
        let fake = Arc::new(FakeHttp::new(|request| {
            if !request.url.ends_with("/api/v1/runs/12") {
                return page(vec![row(12, 2, "failed")], None);
            }
            // The detail of a run has legs where a row of the list has services.
            let mut detail = row(12, 2, "failed");
            detail.as_object_mut().unwrap().remove("services");
            detail["steps"] = json!([{"id": 1, "phase": "run"}, {"id": 2, "phase": "always"}]);
            let leg = |step: i64, service: &str, state: &str| {
                json!({"step_id": step, "kind": "step", "service": service,
                    "version": "1.4.2", "state": state})
            };
            detail["legs"] = json!([
                leg(1, "api", "succeeded"),
                leg(1, "orders", "failed"),
                leg(2, "cleanup", "failed"),
            ]);
            HttpResponse::json(200, &detail)
        }));
        let source = source(&fake);
        let mut item = source.poll().await.unwrap().remove(0);
        item.seen = true;
        let read = source.detail(&item).await.unwrap();
        assert!(read.seen);
        let detail = read.detail.unwrap();
        assert_eq!(detail.chips[0].text, "Failed, 1 of 2");
        let facts: Vec<(&str, &str)> = detail
            .facts
            .iter()
            .map(|f| (f.label.as_str(), f.text.as_str()))
            .collect();
        assert_eq!(
            facts,
            [
                ("Run", "12"),
                ("Environment", "staging"),
                ("Versions", "1.4.2"),
                ("Started by", "Web"),
                ("Created", "25 Dec 2026, 10:00 UTC"),
                ("Finished", "25 Dec 2026, 10:05 UTC"),
            ]
        );
        assert!(detail.actions.is_empty());
        let [failed] = &detail.sections[..] else {
            panic!("one section: {:?}", detail.sections);
        };
        assert_eq!(failed.title, "What failed");
        // Plain rows: Yumdrake's words are never read as Markdown.
        assert!(failed.markdown.is_none() && failed.comments.is_empty());
        let rows: Vec<(Option<&str>, &str)> = failed
            .links
            .iter()
            .map(|l| (l.key.as_deref(), l.title.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    Some("roll-backends / orders"),
                    "tasks keep *stopping*, exit code 1"
                ),
                (None, "missing variable PAYMENTS_URL"),
            ]
        );
    }

    #[tokio::test]
    async fn an_item_of_another_server_or_user_is_not_read() {
        let fake = Arc::new(FakeHttp::new(|_| page(vec![row(12, 2, "failed")], None)));
        let mut item = source(&fake).poll().await.unwrap().remove(0);
        item.external_id = external_id("https://other.example.com", 2, 12);
        assert!(source(&fake).detail(&item).await.is_err());
        item.external_id = external_id(SERVER, 3, 12);
        assert!(source(&fake).detail(&item).await.is_err());
        assert_eq!(fake.requests().len(), 1);
    }

    #[tokio::test]
    async fn only_yumdrakes_own_error_is_a_refusal_with_a_reason() {
        for (body, own) in [
            (json!({"error": {"message": "no"}}), true),
            (json!({"message": "Unauthorized"}), false),
            (json!({"errors": [{"message": "denied"}]}), false),
        ] {
            let fake = Arc::new(FakeHttp::new(move |_| HttpResponse::json(401, &body)));
            let failed = source(&fake).run(12).await.unwrap_err();
            assert_eq!(
                matches!(failed, IntakeError::Refused { .. }),
                own,
                "{failed:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_answer_about_another_run_is_not_shown() {
        let fake = Arc::new(FakeHttp::new(move |request| {
            match request.url.ends_with("/api/v1/runs/12") {
                true => HttpResponse::json(200, &row(13, 2, "failed")),
                false => page(vec![row(12, 2, "failed")], None),
            }
        }));
        let source = source(&fake);
        let item = source.poll().await.unwrap().remove(0);
        assert!(source.detail(&item).await.is_err());
    }

    #[tokio::test]
    async fn a_run_of_somebody_else_says_whose_it_is() {
        let mut answer = row(12, 1, "failed");
        answer["requested_by_name"] = json!("Bo Example");
        answer["via"] = json!("schedule");
        answer["schedule_name"] = json!("nightly");
        let fake = Arc::new(FakeHttp::new(move |_| HttpResponse::json(200, &answer)));
        let source = source(&fake);
        let item = source.item(&source.run(12).await.unwrap());
        assert_eq!(item.external_id, "yum.example.com/2/12");
        let detail = item.detail.as_ref().unwrap();
        assert_eq!(
            detail.subtitle.as_deref(),
            Some("Run 12 · started by Bo Example by a schedule · version 1.4.2")
        );
        assert_eq!(detail.chips[1].text, "Bo Example");
        let read = source.detail(&item).await.unwrap().detail.unwrap();
        let said = |label: &str| {
            let found = read.facts.iter().find(|f| f.label == label);
            found.map(|f| f.text.as_str())
        };
        assert_eq!(said("Started by"), Some("Bo Example, Schedule"));
        assert_eq!(said("Schedule"), Some("nightly"));
    }

    #[tokio::test]
    async fn how_and_when_a_run_began_is_said() {
        for (via, how, fact) in [
            ("assistant", "through the assistant", "Assistant"),
            ("run-job", "by another run", "Another run"),
        ] {
            let mut answer = row(12, 2, "failed");
            answer["via"] = json!(via);
            answer["started_at"] = json!("2026-12-25T10:02:00Z");
            let fake = Arc::new(FakeHttp::new(move |request| {
                match request.url.ends_with("/api/v1/runs/12") {
                    true => HttpResponse::json(200, &answer),
                    false => page(vec![answer.clone()], None),
                }
            }));
            let source = source(&fake);
            let item = source.poll().await.unwrap().remove(0);
            let detail = source.detail(&item).await.unwrap().detail.unwrap();
            let subtitle = detail.subtitle.unwrap();
            assert_eq!(
                subtitle,
                format!("Run 12 · started by you {how} · version 1.4.2")
            );
            let said = |label: &str| {
                let found = detail.facts.iter().find(|f| f.label == label);
                found.map(|f| f.text.as_str())
            };
            assert_eq!(said("Started by"), Some(fact));
            assert_eq!(said("Started"), Some("25 Dec 2026, 10:02 UTC"));
            assert_eq!(said("Created"), None);
        }
    }

    #[tokio::test]
    async fn a_service_has_the_first_version_its_legs_name() {
        let leg = |version: &str| {
            json!({"step_id": 1, "kind": "step", "service": "api",
                "version": version, "state": "failed"})
        };
        let mut answer = row(12, 2, "failed");
        answer.as_object_mut().unwrap().remove("services");
        answer["legs"] = json!([leg(""), leg("1.4.2"), leg("1.5.0")]);
        let fake = Arc::new(FakeHttp::new(move |_| HttpResponse::json(200, &answer)));
        let run = source(&fake).run(12).await.unwrap();
        assert_eq!(run.services[0].version, "1.4.2");
    }

    #[test]
    fn an_external_id_names_server_user_and_run() {
        let id = external_id("https://yum.example.com:8443", 2, 4812);
        assert_eq!(id, "yum.example.com:8443/2/4812");
        assert_eq!(
            parse_external_id(&id),
            Some(("yum.example.com:8443".into(), 2, 4812))
        );
        for bad in ["", "yum.example.com/2", "/2/3", "host/two/3", "a/b/2/3"] {
            assert_eq!(parse_external_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn settles_only_what_a_later_run_covers() {
        const OK: &str = "succeeded";
        const BAD: &str = "failed";
        let earlier = with(run(10), BAD, 2, &[("api", OK), ("orders", BAD)]);
        let bare = with(run(10), BAD, 2, &[]);
        let done = with(run(10), BAD, 2, &[("api", OK), ("orders", OK)]);
        let both = [("api", OK), ("orders", OK)];
        let later = |state, user, services: &[(&str, &str)]| with(run(11), state, user, services);
        let changed = |change: fn(&mut Run)| {
            let mut run = later(OK, 2, &both);
            change(&mut run);
            run
        };
        for (name, newer, older, expected) in [
            (
                "covers and succeeded, another's",
                later(OK, 1, &both),
                &earlier,
                true,
            ),
            (
                "only what failed",
                later(OK, 1, &[("orders", OK)]),
                &earlier,
                true,
            ),
            (
                "covers and failed, the owner's",
                later(BAD, 2, &both),
                &earlier,
                true,
            ),
            (
                "partly failed, the owner's",
                later("partially_succeeded", 2, &both),
                &earlier,
                true,
            ),
            (
                "covers and failed, another's",
                later(BAD, 1, &both),
                &earlier,
                false,
            ),
            (
                "needs reconciliation, the owner's, hides nothing yet",
                later("needs_reconciliation", 2, &both),
                &earlier,
                false,
            ),
            ("still running", later("running", 2, &both), &earlier, false),
            ("cancelled", later("cancelled", 2, &both), &earlier, false),
            (
                "fewer services",
                later(OK, 2, &[("api", OK)]),
                &earlier,
                false,
            ),
            (
                "another environment",
                changed(|r| r.environment = "prod".into()),
                &earlier,
                false,
            ),
            (
                "another job",
                changed(|r| r.job_id = "deploy-web".into()),
                &earlier,
                false,
            ),
            ("older", changed(|r| r.number = 9), &earlier, false),
            ("itself", changed(|r| r.number = 10), &earlier, false),
            (
                "a restore",
                changed(|r| r.kind = "restore".into()),
                &earlier,
                false,
            ),
            (
                "no services before, own success",
                later(OK, 2, &both),
                &bare,
                true,
            ),
            (
                "no services at all, own success",
                later(OK, 2, &[]),
                &bare,
                true,
            ),
            (
                "no services before, another's",
                later(OK, 1, &both),
                &bare,
                false,
            ),
            (
                "no services before, own failure",
                later(BAD, 2, &both),
                &bare,
                false,
            ),
            ("no services after", later(OK, 2, &[]), &earlier, false),
            (
                "failed outside services, another's",
                later(OK, 1, &both),
                &done,
                false,
            ),
            (
                "failed outside services, own success",
                later(OK, 2, &both),
                &done,
                true,
            ),
            (
                "failed outside services, own failure",
                later(BAD, 2, &both),
                &done,
                false,
            ),
        ] {
            assert_eq!(settles(&newer, older, 2), expected, "{name}");
        }
        // Two runs that name nobody are not of the same person.
        let nobodys = with(run(10), BAD, 0, &[("api", BAD)]);
        assert!(!settles(&later(BAD, 0, &both), &nobodys, 0));
        assert!(settles(&later(OK, 0, &both), &nobodys, 0));
    }

    #[tokio::test]
    async fn a_handoff_is_the_prompt_or_says_why_not() {
        let answered = |status: u16, body: Value| async move {
            let fake = Arc::new(FakeHttp::new(move |_| HttpResponse::json(status, &body)));
            let got = source(&fake).handoff(12).await;
            let url = &fake.requests()[0].url;
            assert_eq!(url, "https://yum.example.com/api/v1/runs/12/handoff");
            got
        };
        let long = json!({"prompt": "é".repeat(70_000)});
        // The brief cuts it, and says so there.
        assert_eq!(answered(200, long).await.unwrap().chars().count(), 70_000);
        assert_eq!(answered(404, json!({})).await, Err(HandoffGap::NotKnown));
        assert_eq!(answered(403, json!({})).await, Err(HandoffGap::Off));
        for (status, body) in [(500, json!({})), (200, json!({"prompt": ""}))] {
            let got = answered(status, body).await;
            assert!(matches!(got, Err(HandoffGap::Failed(_))), "{got:?}");
        }
    }

    struct Silent;

    #[async_trait]
    impl HttpClient for Silent {
        async fn send(&self, _: HttpRequest) -> Result<HttpResponse, IntakeError> {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_handoff_that_does_not_come_is_given_up_after_ten_seconds() {
        let source = YumdrakeSource::new(Arc::new(Silent), SERVER, 2, Token::new(TOKEN));
        let started = tokio::time::Instant::now();
        let got = source.handoff(12).await;
        assert!(matches!(got, Err(HandoffGap::Failed(_))), "{got:?}");
        assert_eq!(started.elapsed().as_secs(), 10);
    }

    #[tokio::test]
    async fn a_comment_is_refused_and_sends_nothing() {
        let fake = Arc::new(FakeHttp::new(|_| page(vec![row(12, 2, "failed")], None)));
        let source = source(&fake);
        let item = source.poll().await.unwrap().remove(0);
        let error = source.comment(&item, "hello").await.unwrap_err();
        assert!(matches!(error, IntakeError::Declined(_)), "{error}");
        assert!(source.act(&item, "comment", "hello").await.is_err());
        assert_eq!(fake.requests().len(), 1);
    }

    #[tokio::test]
    async fn the_token_is_in_no_error_or_debug_output() {
        // The second one lies across the place where the reason of a refusal is cut.
        for padding in [0, 290] {
            for status in [200, 401, 403, 500, 503] {
                let fake = Arc::new(FakeHttp::new(move |_| {
                    let echo = format!("{} {TOKEN}", "x".repeat(padding));
                    let mut row = row(12, 2, "failed");
                    row["summary"]["failures"][0]["detail"] = json!(echo);
                    HttpResponse::json(
                        status,
                        &json!({"runs": [row], "prompt": echo, "error": {"message": echo}}),
                    )
                    .with_header("Retry-After", "0")
                }));
                let source = source(&fake);
                let poll = source.poll().await;
                let mut said = format!(
                    "{poll:?} {:?} {:?}",
                    source.run(12).await,
                    source.handoff(12).await
                );
                if let Err(error) = poll {
                    said.push_str(&error.to_string());
                }
                assert!(!said.contains("ymd_"), "{status}, {padding}: {said}");
                assert!(!format!("{:?}", fake.requests()).contains(TOKEN));
            }
        }
    }

    #[tokio::test]
    async fn no_token_is_sent_to_a_server_in_the_clear() {
        let fake = Arc::new(FakeHttp::new(|_| page(vec![], None)));
        let client: Arc<FakeHttp> = fake.clone();
        let source = YumdrakeSource::new(client, "http://yum.example.com", 2, Token::new(TOKEN));
        assert!(source.poll().await.is_err());
        assert!(fake.requests().is_empty());
    }
}
