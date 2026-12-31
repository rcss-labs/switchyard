//! Inbox: sources, polling and the finish-time comment.

use super::connectors::{jira_lacks, no_longer_accepted, service_name, NoLogin};
use super::*;
use std::collections::HashSet;
use std::time::Duration;
use switchyard_intake::check::{poll_failure, PollFailure};
use switchyard_intake::github::GithubSource;
use switchyard_intake::jira::{self, JiraSource};
use switchyard_intake::slack::SlackSource;
use switchyard_intake::yumdrake::YumdrakeSource;
use switchyard_intake::{IntakeError, Source, Token};
use switchyard_proto::{ItemDetail, SourceItem, SourceKind};
use switchyard_secrets::Secret;

/// How long "Refresh" waits for the alarm round of AWS.
const AWS_REFRESH_LIMIT: Duration = Duration::from_secs(20);

pub(super) async fn poll_loop(engine: Arc<Engine>) {
    tokio::time::sleep(Duration::from_secs(5)).await;
    loop {
        let settings = engine.settings();
        if !settings.enabled_sources.is_empty() {
            let _ = engine.poll_sources().await;
        }
        tokio::time::sleep(Duration::from_secs(settings.poll_interval_seconds.max(30))).await;
    }
}

pub(super) fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Jira => "jira",
        SourceKind::Github => "github",
        SourceKind::Slack => "slack",
        SourceKind::Yumdrake => "yumdrake",
        SourceKind::Aws => "aws",
    }
}

/// How long `inbox.open` waits for the source.
pub(super) const OPEN_LIMIT: Duration = Duration::from_secs(15);
/// How long an agent's start waits for an item that was not read yet.
const BRIEF_LIMIT: Duration = Duration::from_secs(10);

/// What the list shows of an item: its type, chips and summary state.
fn slim(detail: ItemDetail) -> ItemDetail {
    ItemDetail {
        type_label: detail.type_label,
        chips: detail.chips,
        digest: detail.digest,
        ..Default::default()
    }
}

/// Why a source could not be asked, in words that do not hold the token.
pub(super) fn failure_words(
    name: &str,
    error: &IntakeError,
    token: &Secret,
) -> (PollFailure, String) {
    let service = service_name(name);
    // A service's own words could repeat what it was sent.
    let safe = |words: &str| words.replace(token.expose(), "[token]");
    let failure = match poll_failure(service, error) {
        PollFailure::Query(reason) => PollFailure::Query(safe(&reason)),
        other => other,
    };
    let words = match &failure {
        // Yumdrake says with a 403 why a login that is known may not look at runs.
        PollFailure::Refused => match error {
            IntakeError::Refused {
                service: "yumdrake",
                status: 403,
                reason,
            } => format!("{service}: {reason}"),
            _ => no_longer_accepted(name),
        },
        PollFailure::Unreachable(words) => words.clone(),
        PollFailure::Query(reason) => format!("{service}: {reason}"),
        PollFailure::Other => match error {
            // Says which service it is itself.
            IntakeError::RateLimited { .. } => error.to_string(),
            _ => format!("{service}: {error}"),
        },
    };
    (failure, safe(&words))
}

impl Engine {
    /// The source with the token it was made with.
    pub(super) async fn source_for(
        &self,
        kind: SourceKind,
    ) -> Result<(Box<dyn Source>, Secret), String> {
        if kind == SourceKind::Aws {
            return Err("AWS is only read: nothing can be written to it.".into());
        }
        if kind == SourceKind::Yumdrake {
            let (source, token) = self.yumdrake_source().await?;
            return Ok((Box::new(source), token));
        }
        let secret = self.source_token(kind).await?;
        let token = Token::new(secret.expose());
        let settings = self.settings();
        let http = self.http.clone();
        let source: Box<dyn Source> = match kind {
            SourceKind::Jira => Box::new(
                JiraSource::new(
                    http,
                    &settings.jira_base_url,
                    &settings.jira_email,
                    token,
                    &settings.jira_jql,
                )
                .map_err(|e| format!("Jira: {e}"))?,
            ),
            SourceKind::Github => Box::new(GithubSource::new(http, token)),
            SourceKind::Slack => Box::new(self.slack_source(&secret)),
            SourceKind::Yumdrake | SourceKind::Aws => unreachable!("handled above"),
        };
        Ok((source, secret))
    }

    pub(super) async fn yumdrake_source(&self) -> Result<(YumdrakeSource, Secret), String> {
        let name = kind_name(SourceKind::Yumdrake);
        let generation = self.connector_generation(name);
        let login = self.yumdrake_login(name).await.map_err(|lacks| {
            if matches!(
                lacks,
                NoLogin::Server | NoLogin::OtherServer | NoLogin::SavedWithoutServer
            ) {
                self.lacking(name, generation, lacks.message());
            }
            format!("Yumdrake: {}", lacks.message())
        })?;
        let user_id = match login.user_id {
            Some(id) => id,
            None => self.identify_yumdrake(&login, generation).await?,
        };
        let token = Token::new(login.token.expose());
        let source = YumdrakeSource::new(self.http.clone(), &login.server, user_id, token);
        Ok((source, login.token))
    }

    pub(super) fn slack_source(&self, secret: &Secret) -> SlackSource {
        SlackSource::new(
            self.http.clone(),
            Token::new(secret.expose()),
            &self.settings().slack_trigger_emoji,
        )
        .with_people(self.digests.people.clone())
    }

    pub(super) async fn source_token(&self, kind: SourceKind) -> Result<Secret, String> {
        let service = service_name(kind_name(kind));
        if kind == SourceKind::Aws {
            return Err(format!("{service}: it has no token"));
        }
        // Its stored value holds the server, too: only `yumdrake_login` takes it apart.
        if kind == SourceKind::Yumdrake {
            return Err(format!("{service}: its token is not read this way"));
        }
        let broker = self.broker.clone();
        let token = super::blocking(self.cfg.secret_timeout, move || {
            broker.connector_token(kind)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{service}: {e}"))?
        .ok_or_else(|| format!("{service}: no token set"))?;
        Ok(token)
    }

    pub(crate) async fn comment_on(&self, item: &SourceItem, body: &str) -> Result<(), String> {
        let (source, _) = self.source_for(item.source).await?;
        source.comment(item, body).await.map_err(|e| e.to_string())
    }

    pub(crate) fn inbox_list(&self, include_dismissed: bool) -> ApiResult {
        let mut items = self.store.list_source_items().map_err(store_err)?;
        let listed = self.listed();
        items.retain(|i| (include_dismissed || !i.dismissed) && listed(i));
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        for item in &mut items {
            item.detail = item.detail.take().map(slim);
        }
        to_value(&items)
    }

    /// Marks the item seen and reads it whole. When its source does not answer, the answer is
    /// the stored item with `detail_error` next to it.
    pub(crate) async fn inbox_open(&self, id: &str) -> ApiResult {
        let mut item = self
            .store
            .get_source_item(id)
            .map_err(store_err)?
            .ok_or_else(|| not_found("inbox item"))?;
        // Only a change is told: an app may open an item again on every event.
        if !item.seen || !item.changes.is_empty() {
            item = self
                .store
                .set_source_item_flags(id, Some(true), None)
                .map_err(store_err)?;
            self.publish_unseen();
        }
        self.aws_seen(id);
        // A Slack item is made by its summary, not on opening.
        if item.source == SourceKind::Slack {
            return to_value(&self.with_slack_actions(item));
        }
        // An AWS item is stored whole: a round writes it.
        if item.source == SourceKind::Aws {
            return to_value(&item);
        }
        match self.read_whole(&item, OPEN_LIMIT).await {
            Ok(read) => to_value(&read),
            Err(words) => {
                let mut answer = to_value(&item)?;
                answer["detail_error"] = words.into();
                Ok(answer)
            }
        }
    }

    /// Reads an item at its source and stores what was read.
    pub(super) async fn read_whole(
        &self,
        item: &SourceItem,
        limit: Duration,
    ) -> Result<SourceItem, String> {
        let name = kind_name(item.source);
        let read = async {
            let (source, token) = self.source_for(item.source).await?;
            source
                .detail(item)
                .await
                .map_err(|e| failure_words(name, &e, &token).1)
        };
        let read = tokio::time::timeout(limit, read)
            .await
            .map_err(|_| format!("{} did not answer in time", service_name(name)))??;
        let stored = self
            .store
            .set_source_item_read(&read)
            .map_err(|e| e.to_string())?;
        // It leaves the list now, or comes back.
        if item.source == SourceKind::Jira && jira::is_over(item) != jira::is_over(&stored) {
            self.publish_unseen();
        }
        Ok(stored)
    }

    /// The item for an agent's brief: read first when it was not read since its last change.
    pub(crate) async fn item_for_brief(&self, item: SourceItem) -> SourceItem {
        if item.source == SourceKind::Slack {
            return self.conversation_for_brief(item, BRIEF_LIMIT).await;
        }
        let read_at = item.detail.as_ref().and_then(|d| d.fetched_at);
        if read_at.is_some_and(|at| at >= item.updated_at) {
            return item;
        }
        // A review is of the commit the owner saw, which this read is not shown to them.
        let seen = item.detail.as_ref().and_then(|d| d.revision.clone());
        // Without an answer the agent starts with what is there.
        let Ok(read) = self.read_whole(&item, BRIEF_LIMIT).await else {
            return item;
        };
        let Some(seen) = seen else {
            return read;
        };
        let kept = self.store.update_source_item(&read.id, |read| {
            if let Some(detail) = &mut read.detail {
                detail.revision = Some(seen);
            }
        });
        kept.unwrap_or(read)
    }

    pub(crate) fn inbox_flags(
        &self,
        id: &str,
        seen: Option<bool>,
        dismissed: Option<bool>,
    ) -> ApiResult {
        let item = self
            .store
            .set_source_item_flags(id, seen, dismissed)
            .map_err(store_err)?;
        if seen == Some(true) || dismissed == Some(true) {
            self.aws_seen(id);
        }
        self.publish_unseen();
        to_value(&item)
    }

    pub(crate) fn inbox_dismiss_many(&self, ids: &[String]) -> ApiResult {
        let dismissed = self.store.dismiss_source_items(ids).map_err(store_err)?;
        for id in ids {
            self.aws_seen(id);
        }
        self.publish_unseen();
        Ok(json!({"dismissed": dismissed}))
    }

    pub(crate) fn publish_unseen(&self) {
        let unseen = self
            .store
            .list_source_items()
            .map(|items| {
                let listed = self.listed();
                let unseen = |i: &&SourceItem| !i.seen && !i.dismissed && listed(i);
                items.iter().filter(unseen).count() as u32
            })
            .unwrap_or(0);
        self.bus.publish(&Event::InboxChanged { unseen });
    }

    /// Takes what a source has now into the store.
    async fn take_from(
        &self,
        kind: SourceKind,
        source: Box<dyn Source>,
        token: &Secret,
        errors: &mut Vec<String>,
    ) -> Result<(), IntakeError> {
        if kind == SourceKind::Slack {
            let slack = self.slack_source(token);
            return self.look_at_slack(&slack, errors).await;
        }
        let polled = source.poll().await?;
        for item in &polled {
            if let Err(e) = self.store_polled(item) {
                errors.push(format!("{}: {e}", service_name(kind_name(kind))));
            }
        }
        if kind == SourceKind::Jira {
            if let Err(e) = self.look_for_finished_tickets(&polled).await {
                tracing::warn!("finished tickets may stay in the Inbox: {e}");
            }
        }
        Ok(())
    }

    /// The usual query does not return a finished ticket, so nothing says that one is over. The
    /// listed ones that a poll did not return are asked for their status.
    async fn look_for_finished_tickets(&self, polled: &[SourceItem]) -> Result<(), String> {
        let returned: HashSet<&str> = polled.iter().map(|i| i.external_id.as_str()).collect();
        let missing: Vec<SourceItem> = {
            let listed = self.listed();
            let items = self.store.list_source_items().map_err(|e| e.to_string())?;
            let missing = items.into_iter().filter(|item| {
                item.source == SourceKind::Jira
                    && !returned.contains(item.external_id.as_str())
                    && listed(item)
            });
            missing.collect()
        };
        if missing.is_empty() {
            return Ok(());
        }
        let (jira, token) = self.boards_jira().await?;
        let keys: Vec<String> = missing.iter().map(|i| i.external_id.clone()).collect();
        let statuses = jira
            .statuses_of(&keys)
            .await
            .map_err(|e| failure_words("jira", &e, &token).1)?;
        for (key, status) in statuses.iter().filter(|(_, status)| status.is_over()) {
            for item in missing.iter().filter(|item| item.external_id == *key) {
                self.store
                    .update_source_item(&item.id, |item| status.put_into(item))
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// What the owner asks for with "Refresh": AWS too, whose own rounds keep other times. It
    /// never asks about costs.
    pub(crate) async fn inbox_refresh(&self) -> ApiResult {
        let aws = async {
            if self.settings().enabled_sources.contains(&SourceKind::Aws) {
                // The round goes on; what it finds later comes by the usual events.
                let _ = tokio::time::timeout(AWS_REFRESH_LIMIT, self.aws_alarm_round()).await;
            }
        };
        let (polled, ()) = tokio::join!(self.poll_sources(), aws);
        polled
    }

    /// Each poll also says whether its connection works.
    async fn poll_sources(&self) -> ApiResult {
        let mut errors = Vec::new();
        for kind in self.settings().enabled_sources {
            // Has rounds of its own, at other times.
            if kind == SourceKind::Aws {
                continue;
            }
            let name = kind_name(kind);
            let generation = self.connector_generation(name);
            if kind == SourceKind::Jira {
                if let Some(lacks) = jira_lacks(&self.settings()) {
                    errors.push(format!("Jira: {lacks}"));
                    self.lacking(name, generation, lacks);
                    continue;
                }
            }
            // Yumdrake is looked at by its own source, which is not only polled.
            let made = match kind {
                SourceKind::Yumdrake => match self.yumdrake_source().await {
                    Ok((source, token)) => Ok((self.look_at_yumdrake(&source).await, token)),
                    Err(e) => Err(e),
                },
                _ => match self.source_for(kind).await {
                    Ok((source, token)) => {
                        let polled = self.take_from(kind, source, &token, &mut errors).await;
                        Ok((polled, token))
                    }
                    Err(e) => Err(e),
                },
            };
            let (polled, token) = match made {
                Ok(made) => made,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            let failure = match polled {
                Ok(()) => None,
                Err(e) => {
                    let (failure, words) = failure_words(name, &e, &token);
                    errors.push(words.clone());
                    Some((failure, words))
                }
            };
            self.source_polled(kind, generation, &token, failure.as_ref())
                .await;
        }
        self.publish_unseen();
        self.summarize_waiting();
        Ok(json!({"errors": errors}))
    }
}
