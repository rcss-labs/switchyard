//! Inbox: sources, polling and the finish-time comment.

use super::*;
use std::time::Duration;
use switchyard_intake::github::GithubSource;
use switchyard_intake::jira::JiraSource;
use switchyard_intake::slack::SlackSource;
use switchyard_intake::{Source, Token};
use switchyard_proto::{SourceItem, SourceKind};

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

fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Jira => "jira",
        SourceKind::Github => "github",
        SourceKind::Slack => "slack",
    }
}

impl Engine {
    async fn source_for(&self, kind: SourceKind) -> Result<Box<dyn Source>, String> {
        let broker = self.broker.clone();
        let token = super::blocking(self.cfg.secret_timeout, move || {
            broker.connector_token(kind)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{}: {e}", kind_name(kind)))?
        .ok_or_else(|| format!("{}: no token set", kind_name(kind)))?;
        let token = Token::new(token.expose());
        let settings = self.settings();
        let http = self.http.clone();
        Ok(match kind {
            SourceKind::Jira => Box::new(
                JiraSource::new(
                    http,
                    &settings.jira_base_url,
                    &settings.jira_email,
                    token,
                    &settings.jira_jql,
                )
                .map_err(|e| format!("jira: {e}"))?,
            ),
            SourceKind::Github => Box::new(GithubSource::new(http, token)),
            SourceKind::Slack => {
                Box::new(SlackSource::new(http, token, &settings.slack_trigger_emoji))
            }
        })
    }

    pub(crate) async fn comment_on(&self, item: &SourceItem, body: &str) -> Result<(), String> {
        let source = self.source_for(item.source).await?;
        source.comment(item, body).await.map_err(|e| e.to_string())
    }

    pub(crate) fn inbox_list(&self, include_dismissed: bool) -> ApiResult {
        let mut items = self.store.list_source_items().map_err(store_err)?;
        items.retain(|i| include_dismissed || !i.dismissed);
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

    pub(crate) fn publish_unseen(&self) {
        let unseen = self
            .store
            .list_source_items()
            .map(|items| items.iter().filter(|i| !i.seen && !i.dismissed).count() as u32)
            .unwrap_or(0);
        self.bus.publish(&Event::InboxChanged { unseen });
    }

    pub(crate) async fn inbox_refresh(&self) -> ApiResult {
        let mut errors = Vec::new();
        for kind in self.settings().enabled_sources {
            let source = match self.source_for(kind).await {
                Ok(s) => s,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            match source.poll().await {
                Ok(items) => {
                    for item in items {
                        if let Err(e) = self.store.upsert_source_item(&item) {
                            errors.push(format!("{}: {e}", kind_name(kind)));
                        }
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", kind_name(kind))),
            }
        }
        self.publish_unseen();
        Ok(json!({"errors": errors}))
    }
}
