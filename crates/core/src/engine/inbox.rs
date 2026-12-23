//! Inbox: sources, polling and the finish-time comment.

use super::connectors::{jira_lacks, no_longer_accepted, service_name};
use super::*;
use std::time::Duration;
use switchyard_intake::check::{poll_failure, PollFailure};
use switchyard_intake::github::GithubSource;
use switchyard_intake::jira::JiraSource;
use switchyard_intake::slack::{mention_cutoff, SlackOptions, SlackSource};
use switchyard_intake::{Source, Token};
use switchyard_proto::{Settings, SourceItem, SourceKind};
use switchyard_secrets::Secret;

pub(super) async fn poll_loop(engine: Arc<Engine>) {
    tokio::time::sleep(Duration::from_secs(5)).await;
    loop {
        let settings = engine.settings();
        if !settings.enabled_sources.is_empty() {
            let _ = engine.inbox_refresh().await;
        }
        tokio::time::sleep(Duration::from_secs(settings.poll_interval_seconds.max(30))).await;
    }
}

pub(super) fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Jira => "jira",
        SourceKind::Github => "github",
        SourceKind::Slack => "slack",
    }
}

/// Whether the Slack settings let an item through. They apply to what was fetched earlier too, so
/// a changed setting works at once; an item a session works on is always listed.
fn listed(item: &SourceItem, settings: &Settings) -> bool {
    if item.source != SourceKind::Slack || item.session_id.is_some() {
        return true;
    }
    match item.status.as_str() {
        "mention" => {
            settings.slack_mentions
                && mention_cutoff(settings.slack_mention_days)
                    .is_none_or(|cutoff| item.updated_at >= cutoff)
        }
        "saved" => settings.slack_saved,
        "reacted" => settings.slack_reactions,
        _ => true,
    }
}

impl Engine {
    /// The source with the token it was made with.
    async fn source_for(&self, kind: SourceKind) -> Result<(Box<dyn Source>, Secret), String> {
        let service = service_name(kind_name(kind));
        let broker = self.broker.clone();
        let token = super::blocking(self.cfg.secret_timeout, move || {
            broker.connector_token(kind)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{service}: {e}"))?
        .ok_or_else(|| format!("{service}: no token set"))?;
        let secret = token;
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
            SourceKind::Slack => Box::new(
                SlackSource::new(http, token, &settings.slack_trigger_emoji).with_options(
                    SlackOptions {
                        mentions: settings.slack_mentions,
                        saved: settings.slack_saved,
                        reactions: settings.slack_reactions,
                        mention_days: settings.slack_mention_days,
                    },
                ),
            ),
        };
        Ok((source, secret))
    }

    pub(crate) async fn comment_on(&self, item: &SourceItem, body: &str) -> Result<(), String> {
        let (source, _) = self.source_for(item.source).await?;
        source.comment(item, body).await.map_err(|e| e.to_string())
    }

    pub(crate) fn inbox_list(&self, include_dismissed: bool) -> ApiResult {
        let mut items = self.store.list_source_items().map_err(store_err)?;
        let settings = self.settings();
        items.retain(|i| (include_dismissed || !i.dismissed) && listed(i, &settings));
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        to_value(&items)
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
        self.publish_unseen();
        to_value(&item)
    }

    pub(crate) fn inbox_dismiss_many(&self, ids: &[String]) -> ApiResult {
        let dismissed = self.store.dismiss_source_items(ids).map_err(store_err)?;
        self.publish_unseen();
        Ok(json!({"dismissed": dismissed}))
    }

    pub(crate) fn publish_unseen(&self) {
        let settings = self.settings();
        let unseen = self
            .store
            .list_source_items()
            .map(|items| {
                let unseen = |i: &&SourceItem| !i.seen && !i.dismissed && listed(i, &settings);
                items.iter().filter(unseen).count() as u32
            })
            .unwrap_or(0);
        self.bus.publish(&Event::InboxChanged { unseen });
    }

    /// Each poll also says whether its connection works.
    pub(crate) async fn inbox_refresh(&self) -> ApiResult {
        let mut errors = Vec::new();
        for kind in self.settings().enabled_sources {
            let name = kind_name(kind);
            let generation = self.connector_generation(name);
            if kind == SourceKind::Jira {
                if let Some(lacks) = jira_lacks(&self.settings()) {
                    errors.push(format!("Jira: {lacks}"));
                    self.lacking(name, generation, lacks);
                    continue;
                }
            }
            let (source, token) = match self.source_for(kind).await {
                Ok(made) => made,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            // With every type off, Slack is not asked, so nothing is learnt about it.
            let settings = self.settings();
            let asked = kind != SourceKind::Slack
                || settings.slack_mentions
                || settings.slack_saved
                || settings.slack_reactions;
            let failure = match source.poll().await {
                Ok(items) => {
                    for item in items {
                        if let Err(e) = self.store.upsert_source_item(&item) {
                            errors.push(format!("{}: {e}", service_name(name)));
                        }
                    }
                    None
                }
                Err(e) => {
                    let service = service_name(name);
                    let failure = poll_failure(service, &e);
                    let words = match &failure {
                        PollFailure::Refused => no_longer_accepted(name),
                        PollFailure::Unreachable(words) => words.clone(),
                        PollFailure::Query(reason) => format!("{service}: {reason}"),
                        PollFailure::Other => format!("{service}: {e}"),
                    };
                    // A service's own words could repeat what it was sent.
                    errors.push(words.replace(token.expose(), "[token]"));
                    Some(failure)
                }
            };
            let failure = failure.map(|failure| match failure {
                PollFailure::Query(reason) => {
                    PollFailure::Query(reason.replace(token.expose(), "[token]"))
                }
                other => other,
            });
            if asked {
                self.source_polled(kind, generation, &token, failure.as_ref())
                    .await;
            }
        }
        self.publish_unseen();
        Ok(json!({"errors": errors}))
    }
}
