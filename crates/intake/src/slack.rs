//! Slack intake with a user token (`xoxp-`).
//!
//! * Mentions: `search.messages` (scope `search:read`).
//! * Saved items: `todos.list` (scope `todos:read`). The old `stars.list`
//!   is deprecated and no longer lists new saves, so it is not used.
//! * Trigger emoji: `reactions.list` (scope `reactions:read`), filtered to
//!   messages carrying the trigger emoji from the token's owner.
//! * Comment: `chat.postMessage` in the message's thread (scope `chat:write`).
//!
//! See docs/slack.md.

use crate::error::IntakeError;
use crate::http::{send_checked, HttpClient, HttpRequest, RetryPolicy};
use crate::source::{ensure_kind, truncate_title, Source, Token};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use switchyard_proto::model::{SourceItem, SourceKind};

const SERVICE: &str = "slack";
pub const DEFAULT_API_BASE: &str = "https://slack.com/api";
const MAX_PAGES: usize = 5;

/// Slack errors that mean "this feature is not available to this token or
/// workspace", so the rest of the poll should still work.
const FEATURE_UNAVAILABLE: &[&str] = &[
    "feature_not_enabled",
    "enterprise_is_restricted",
    "missing_scope",
    "unknown_method",
    "not_allowed_token_type",
];

/// Which kinds of Slack items to fetch, and how old a mention may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlackOptions {
    pub mentions: bool,
    pub saved: bool,
    pub reactions: bool,
    /// Mentions from the last this many days; 0 is no limit.
    pub mention_days: u32,
}

impl Default for SlackOptions {
    fn default() -> Self {
        Self {
            mentions: true,
            saved: true,
            reactions: true,
            mention_days: 0,
        }
    }
}

/// The time before which a mention is too old; `None` with no limit.
pub fn mention_cutoff(days: u32) -> Option<DateTime<Utc>> {
    (days > 0).then(|| Utc::now() - Duration::days(i64::from(days)))
}

pub struct SlackSource {
    options: SlackOptions,
    client: Arc<dyn HttpClient>,
    api_base: String,
    token: Token,
    trigger_emoji: String,
    retry: RetryPolicy,
}

impl SlackSource {
    pub fn new(client: Arc<dyn HttpClient>, token: Token, trigger_emoji: &str) -> Self {
        Self {
            options: SlackOptions::default(),
            client,
            api_base: DEFAULT_API_BASE.to_string(),
            token,
            trigger_emoji: trigger_emoji.trim_matches(':').to_string(),
            retry: RetryPolicy::default(),
        }
    }

    pub fn with_options(mut self, options: SlackOptions) -> Self {
        self.options = options;
        self
    }

    fn authed(&self, request: HttpRequest) -> HttpRequest {
        request.header("Authorization", format!("Bearer {}", self.token.expose()))
    }

    /// Calls a Web API method and turns `ok: false` into an error.
    async fn call_get(&self, method: &str, query: &[(&str, &str)]) -> Result<Value, IntakeError> {
        let mut url = format!("{}/{method}", self.api_base);
        for (i, (key, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&format!("{}={}", key, percent_encode(value)));
        }
        let response = send_checked(
            self.client.as_ref(),
            SERVICE,
            self.authed(HttpRequest::get(url)),
            &self.retry,
        )
        .await?;
        check_ok(response.parse_json(SERVICE)?)
    }

    async fn call_post(&self, method: &str, body: &Value) -> Result<Value, IntakeError> {
        let url = format!("{}/{method}", self.api_base);
        let response = send_checked(
            self.client.as_ref(),
            SERVICE,
            self.authed(HttpRequest::post_json(url, body)),
            &self.retry,
        )
        .await?;
        check_ok(response.parse_json(SERVICE)?)
    }

    async fn mentions(&self, user_id: &str) -> Result<Vec<SourceItem>, IntakeError> {
        let mut query = format!("<@{user_id}>");
        let cutoff = mention_cutoff(self.options.mention_days);
        // Slack's `after:` leaves out the named day, in the user's time zone: two days before the
        // limit loses nothing anywhere, and the exact limit is applied to each `ts` below.
        if let Some(day) = cutoff.map(|c| c - Duration::days(2)) {
            query.push_str(&day.format(" after:%Y-%m-%d").to_string());
        }
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let page_text = page.to_string();
            let result = self
                .call_get(
                    "search.messages",
                    &[
                        ("query", &query),
                        ("count", "50"),
                        ("page", &page_text),
                        ("sort", "timestamp"),
                        ("sort_dir", "desc"),
                    ],
                )
                .await?;
            let (mut found_any, mut recent) = (false, false);
            for found in result["messages"]["matches"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let (Some(channel), Some(ts)) =
                    (found["channel"]["id"].as_str(), found["ts"].as_str())
                else {
                    continue;
                };
                let item = message_item(
                    channel,
                    ts,
                    found["text"].as_str().unwrap_or(""),
                    found["permalink"].as_str().unwrap_or(""),
                    "mention",
                );
                found_any = true;
                if cutoff.is_none_or(|c| item.updated_at >= c) {
                    recent = true;
                    items.push(item);
                }
            }
            let pages = result["messages"]["paging"]["pages"].as_u64().unwrap_or(1);
            // Newest first: after a page of only older ones there is nothing left to find.
            if page as u64 >= pages || (found_any && !recent) {
                break;
            }
        }
        Ok(items)
    }

    async fn saved(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut body = json!({"status": "pending", "limit": 50});
            if let Some(cursor) = &cursor {
                body["cursor"] = json!(cursor);
            }
            let result = match self.call_post("todos.list", &body).await {
                Ok(result) => result,
                Err(IntakeError::Api { message, .. })
                    if FEATURE_UNAVAILABLE.contains(&message.as_str()) =>
                {
                    tracing::warn!(error = %message, "slack saved items unavailable, skipping");
                    return Ok(items);
                }
                Err(e) => return Err(e),
            };
            for todo in result["todos"].as_array().into_iter().flatten() {
                let title = todo["title"].as_str().unwrap_or("");
                match (todo["channel_id"].as_str(), todo["message_ts"].as_str()) {
                    (Some(channel), Some(ts)) => items.push(message_item(
                        channel,
                        ts,
                        title,
                        todo["permalink"].as_str().unwrap_or(""),
                        "saved",
                    )),
                    _ => {
                        if let Some(id) = todo["id"].as_str() {
                            let mut item = message_item("todo", id, title, "", "saved");
                            item.external_id = format!("todo:{id}");
                            item.id = format!("slack:todo:{id}");
                            item.updated_at = todo["date_created"]
                                .as_i64()
                                .and_then(|s| DateTime::from_timestamp(s, 0))
                                .unwrap_or_else(Utc::now);
                            items.push(item);
                        }
                    }
                }
            }
            cursor = result["response_metadata"]["next_cursor"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(items)
    }

    async fn trigger_reactions(&self, user_id: &str) -> Result<Vec<SourceItem>, IntakeError> {
        let mut items = Vec::new();
        let mut cursor = String::new();
        for _ in 0..MAX_PAGES {
            let mut query = vec![("count", "100"), ("full", "true")];
            if !cursor.is_empty() {
                query.push(("cursor", cursor.as_str()));
            }
            let result = self.call_get("reactions.list", &query).await?;
            for entry in result["items"].as_array().into_iter().flatten() {
                if entry["type"].as_str() != Some("message") {
                    continue;
                }
                let message = &entry["message"];
                let has_trigger = message["reactions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| {
                        r["name"].as_str() == Some(self.trigger_emoji.as_str())
                            && r["users"].as_array().is_some_and(|users| {
                                users.iter().any(|u| u.as_str() == Some(user_id))
                            })
                    });
                let (Some(channel), Some(ts)) = (entry["channel"].as_str(), message["ts"].as_str())
                else {
                    continue;
                };
                if !has_trigger {
                    continue;
                }
                let permalink = match self
                    .call_get(
                        "chat.getPermalink",
                        &[("channel", channel), ("message_ts", ts)],
                    )
                    .await
                {
                    Ok(p) => p["permalink"].as_str().unwrap_or("").to_string(),
                    Err(_) => String::new(),
                };
                items.push(message_item(
                    channel,
                    ts,
                    message["text"].as_str().unwrap_or(""),
                    &permalink,
                    "reacted",
                ));
            }
            cursor = result["response_metadata"]["next_cursor"]
                .as_str()
                .unwrap_or("")
                .to_string();
            if cursor.is_empty() {
                break;
            }
        }
        Ok(items)
    }
}

#[async_trait]
impl Source for SlackSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Slack
    }

    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let options = self.options;
        // Saved items are the token owner's anyway; the other two search for the user's id.
        let user_id = if options.mentions || options.reactions {
            let auth = self.call_get("auth.test", &[]).await?;
            let user_id = auth["user_id"]
                .as_str()
                .ok_or_else(|| IntakeError::BadResponse {
                    service: SERVICE,
                    message: "auth.test returned no user_id".into(),
                })?;
            user_id.to_string()
        } else {
            String::new()
        };

        let mut items = Vec::new();
        if options.mentions {
            items.extend(self.mentions(&user_id).await?);
        }
        if options.saved {
            items.extend(self.saved().await?);
        }
        if options.reactions {
            items.extend(self.trigger_reactions(&user_id).await?);
        }

        let mut seen = HashSet::new();
        items.retain(|item| seen.insert(item.external_id.clone()));
        Ok(items)
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Slack)?;
        let (channel, ts) = item.external_id.split_once(':').ok_or_else(|| {
            IntakeError::Invalid(format!(
                "not a Slack message reference: {}",
                item.external_id
            ))
        })?;
        if channel == "todo" || channel.starts_with("todo") {
            return Err(IntakeError::Invalid(
                "saved item has no message to reply to".into(),
            ));
        }
        self.call_post(
            "chat.postMessage",
            &json!({"channel": channel, "thread_ts": ts, "text": body}),
        )
        .await?;
        Ok(())
    }
}

fn check_ok(value: Value) -> Result<Value, IntakeError> {
    if value["ok"].as_bool() == Some(true) {
        Ok(value)
    } else {
        Err(IntakeError::Api {
            service: SERVICE,
            message: value["error"]
                .as_str()
                .unwrap_or("unknown_error")
                .to_string(),
        })
    }
}

fn message_item(channel: &str, ts: &str, text: &str, permalink: &str, status: &str) -> SourceItem {
    let external_id = format!("{channel}:{ts}");
    SourceItem {
        id: format!("slack:{external_id}"),
        source: SourceKind::Slack,
        url: permalink.to_string(),
        title: truncate_title(text, 80),
        body: text.to_string(),
        status: status.to_string(),
        external_id,
        seen: false,
        dismissed: false,
        changes: Vec::new(),
        session_id: None,
        detail: None,
        updated_at: ts
            .split('.')
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|s| DateTime::from_timestamp(s, 0))
            .unwrap_or_else(Utc::now),
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpResponse};

    fn router(req: &HttpRequest) -> HttpResponse {
        let url = req.url.as_str();
        let body = if url.contains("/auth.test") {
            json!({"ok": true, "user_id": "U1"})
        } else if url.contains("/search.messages") {
            json!({"ok": true, "messages": {"paging": {"pages": 1}, "matches": [
                {"ts": "1714557600.000100", "text": "hey <@U1> look\nsecond line", "permalink": "https://w.slack.com/archives/C1/p1", "channel": {"id": "C1"}}
            ]}})
        } else if url.contains("/todos.list") {
            json!({"ok": true, "todos": [
                {"id": "Tx1", "title": "saved msg", "status": "pending", "source_type": "message", "channel_id": "C2", "message_ts": "1714557700.000200", "permalink": "https://w.slack.com/archives/C2/p2"},
                {"id": "Tx2", "title": "manual", "status": "pending", "source_type": "manual", "date_created": 1714557800}
            ], "response_metadata": {"next_cursor": ""}})
        } else if url.contains("/reactions.list") {
            json!({"ok": true, "items": [
                {"type": "message", "channel": "C3", "message": {"ts": "1714557900.000300", "text": "do this", "reactions": [
                    {"name": "robot_face", "users": ["U1"], "count": 1}]}},
                {"type": "message", "channel": "C4", "message": {"ts": "1714558000.000400", "text": "other", "reactions": [
                    {"name": "robot_face", "users": ["U9"], "count": 1}, {"name": "eyes", "users": ["U1"], "count": 1}]}}
            ], "response_metadata": {"next_cursor": ""}})
        } else if url.contains("/chat.getPermalink") {
            json!({"ok": true, "permalink": "https://w.slack.com/archives/C3/p3"})
        } else if url.contains("/chat.postMessage") {
            json!({"ok": true})
        } else {
            json!({"ok": false, "error": "unknown_method"})
        };
        HttpResponse::json(200, &body)
    }

    fn source(fake: Arc<FakeHttp>) -> SlackSource {
        SlackSource::new(fake, Token::new("xoxp-secret"), ":robot_face:")
    }

    #[tokio::test]
    async fn poll_combines_mentions_saved_items_and_trigger_reactions() {
        let fake = Arc::new(FakeHttp::new(router));
        let items = source(fake.clone()).poll().await.unwrap();
        let ids: Vec<_> = items.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "C1:1714557600.000100",
                "C2:1714557700.000200",
                "todo:Tx2",
                "C3:1714557900.000300"
            ]
        );
        assert_eq!(items[0].title, "hey <@U1> look");
        assert_eq!(items[0].status, "mention");
        assert_eq!(items[1].status, "saved");
        assert_eq!(items[3].status, "reacted");
        assert_eq!(items[3].url, "https://w.slack.com/archives/C3/p3");
        for request in fake.requests() {
            assert!(!request.url.contains("xoxp-secret"));
            assert_eq!(
                request.header_value("authorization"),
                Some("Bearer xoxp-secret")
            );
        }
    }

    #[tokio::test]
    async fn mention_query_is_percent_encoded() {
        let fake = Arc::new(FakeHttp::new(router));
        source(fake.clone()).poll().await.unwrap();
        let search = fake
            .requests()
            .into_iter()
            .find(|r| r.url.contains("search.messages"))
            .unwrap();
        assert!(search.url.contains("query=%3C%40U1%3E"));
    }

    #[tokio::test]
    async fn saved_items_unavailable_does_not_fail_the_poll() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.contains("/todos.list") {
                HttpResponse::json(200, &json!({"ok": false, "error": "feature_not_enabled"}))
            } else {
                router(req)
            }
        }));
        let items = source(fake).poll().await.unwrap();
        assert_eq!(items.len(), 2);
    }

    #[tokio::test]
    async fn api_error_is_reported() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"ok": false, "error": "invalid_auth"}))
        }));
        let err = source(fake).poll().await.unwrap_err();
        assert!(matches!(err, IntakeError::Api { message, .. } if message == "invalid_auth"));
    }

    #[tokio::test]
    async fn comment_replies_in_thread() {
        let fake = Arc::new(FakeHttp::new(router));
        let src = source(fake.clone());
        let item = message_item("C1", "1714557600.000100", "x", "", "mention");
        src.comment(&item, "done").await.unwrap();
        let request = &fake.requests()[0];
        assert!(request.url.ends_with("/chat.postMessage"));
        let body = request.body_json().unwrap();
        assert_eq!(body["channel"], "C1");
        assert_eq!(body["thread_ts"], "1714557600.000100");
        assert_eq!(body["text"], "done");
    }

    #[tokio::test]
    async fn comment_on_manual_saved_item_is_rejected() {
        let fake = Arc::new(FakeHttp::new(router));
        let src = source(fake.clone());
        let mut item = message_item("todo", "Tx2", "x", "", "saved");
        item.external_id = "todo:Tx2".into();
        assert!(src.comment(&item, "x").await.is_err());
        assert!(fake.requests().is_empty());
    }

    fn ts_days_ago(days: i64) -> String {
        format!("{}.000100", Utc::now().timestamp() - days * 86_400)
    }

    fn matches_page(pages: u64, stamps: &[&str]) -> Value {
        let matches: Vec<Value> = stamps
            .iter()
            .map(|ts| json!({"ts": ts, "text": "<@U1>", "permalink": "", "channel": {"id": "C1"}}))
            .collect();
        json!({"ok": true, "messages": {"paging": {"pages": pages}, "matches": matches}})
    }

    fn options(mentions: bool, saved: bool, reactions: bool, mention_days: u32) -> SlackOptions {
        SlackOptions {
            mentions,
            saved,
            reactions,
            mention_days,
        }
    }

    fn methods(fake: &FakeHttp) -> Vec<String> {
        fake.requests()
            .iter()
            .map(|r| {
                let path = r.url.split('?').next().unwrap();
                path.rsplit('/').next().unwrap().to_string()
            })
            .collect()
    }

    #[tokio::test]
    async fn a_type_that_is_off_makes_no_request() {
        for (chosen, expected) in [
            (options(false, true, false, 7), vec!["todos.list"]),
            (
                options(true, false, false, 7),
                vec!["auth.test", "search.messages"],
            ),
            (
                options(false, false, true, 7),
                vec!["auth.test", "reactions.list", "chat.getPermalink"],
            ),
            (options(false, false, false, 7), vec![]),
        ] {
            let fake = Arc::new(FakeHttp::new(router));
            source(fake.clone())
                .with_options(chosen)
                .poll()
                .await
                .unwrap();
            assert_eq!(methods(&fake), expected, "{chosen:?}");
        }
    }

    #[tokio::test]
    async fn old_mentions_are_dropped_and_paging_stops_at_them() {
        let (fresh, old) = (ts_days_ago(1), ts_days_ago(8));
        let older = ts_days_ago(9);
        let fake = Arc::new(FakeHttp::new(move |req| {
            if !req.url.contains("/search.messages") {
                return router(req);
            }
            let page = if req.url.contains("&page=1&") {
                matches_page(5, &[&fresh, &old])
            } else {
                matches_page(5, &[&older])
            };
            HttpResponse::json(200, &page)
        }));
        let items = source(fake.clone())
            .with_options(options(true, false, false, 7))
            .poll()
            .await
            .unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        assert!(items[0].updated_at > Utc::now() - Duration::days(2));
        assert_eq!(methods(&fake).len(), 3, "auth.test and two search pages");
    }

    #[tokio::test]
    async fn the_mention_search_names_a_day_two_before_the_limit() {
        let after = |days: i64| {
            let day = (Utc::now() - Duration::days(days + 2)).format("%Y-%m-%d");
            format!("after%3A{day}")
        };
        let search = |days| async move {
            let fake = Arc::new(FakeHttp::new(router));
            source(fake.clone())
                .with_options(options(true, false, false, days))
                .poll()
                .await
                .unwrap();
            fake.requests()
                .into_iter()
                .find(|r| r.url.contains("search.messages"))
                .unwrap()
                .url
        };
        let before = after(7);
        let url = search(7).await;
        assert!(url.contains(&before) || url.contains(&after(7)), "{url}");
        let url = search(0).await;
        assert!(url.contains("query=%3C%40U1%3E&"), "{url}");
    }

    #[tokio::test]
    async fn a_message_still_arrives_under_another_type_when_its_mention_does_not_count() {
        let old = ts_days_ago(30);
        let both = {
            let old = old.clone();
            move |req: &HttpRequest| {
                if req.url.contains("/search.messages") {
                    HttpResponse::json(200, &matches_page(1, &[&old]))
                } else if req.url.contains("/todos.list") {
                    HttpResponse::json(
                        200,
                        &json!({"ok": true, "todos": [{"id": "T", "title": "x", "channel_id": "C1", "message_ts": old}]}),
                    )
                } else {
                    router(req)
                }
            }
        };
        for chosen in [
            options(true, true, false, 7),
            options(false, true, false, 0),
        ] {
            let fake = Arc::new(FakeHttp::new(both.clone()));
            let items = source(fake).with_options(chosen).poll().await.unwrap();
            assert_eq!(items.len(), 1, "{chosen:?}: {items:?}");
            assert_eq!(items[0].status, "saved");
        }
    }
}
