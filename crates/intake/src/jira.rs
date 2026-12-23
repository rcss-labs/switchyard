//! Jira Cloud intake. Uses the enhanced search endpoint
//! `POST /rest/api/3/search/jql` (the old `/rest/api/3/search` was removed)
//! with `nextPageToken` pagination.

use crate::error::IntakeError;
use crate::http::{send_checked, HttpClient, HttpRequest, RetryPolicy};
use crate::source::{ensure_kind, Source, Token};
use async_trait::async_trait;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_proto::model::{SourceItem, SourceKind};

const SERVICE: &str = "jira";
const PAGE_SIZE: u32 = 50;
const MAX_PAGES: usize = 100;

pub struct JiraSource {
    client: Arc<dyn HttpClient>,
    base_url: String,
    email: String,
    token: Token,
    jql: String,
    retry: RetryPolicy,
}

impl JiraSource {
    pub fn new(
        client: Arc<dyn HttpClient>,
        base_url: &str,
        email: &str,
        token: Token,
        jql: &str,
    ) -> Result<Self, IntakeError> {
        let base_url = base_url.trim().trim_end_matches('/').to_string();
        if !base_url.starts_with("https://") {
            return Err(IntakeError::Config(
                "jira base URL must start with https://".into(),
            ));
        }
        Ok(Self {
            client,
            base_url,
            email: email.to_string(),
            token,
            jql: jql.to_string(),
            retry: RetryPolicy::default(),
        })
    }

    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    fn auth_header(&self) -> String {
        let raw = format!("{}:{}", self.email, self.token.expose());
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(raw)
        )
    }
}

#[async_trait]
impl Source for JiraSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Jira
    }

    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let url = format!("{}/rest/api/3/search/jql", self.base_url);
        let mut items = Vec::new();
        let mut page_token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut body = json!({
                "jql": self.jql,
                "fields": ["summary", "description", "status", "updated"],
                "maxResults": PAGE_SIZE,
            });
            if let Some(token) = &page_token {
                body["nextPageToken"] = json!(token);
            }
            let request = HttpRequest::post_json(&url, &body)
                .header("Authorization", self.auth_header())
                .header("Accept", "application/json");
            let response = send_checked(self.client.as_ref(), SERVICE, request, &self.retry)
                .await
                .map_err(about_the_query)?;
            let page = response.parse_json(SERVICE)?;
            for issue in page["issues"].as_array().into_iter().flatten() {
                items.push(self.parse_issue(issue)?);
            }
            let next = page["nextPageToken"].as_str().map(str::to_string);
            let is_last = page["isLast"].as_bool().unwrap_or(next.is_none());
            // A repeated token would loop forever; treat it as the end.
            if is_last || next.is_none() || next == page_token {
                if items.is_empty() {
                    self.check_login().await?;
                }
                return Ok(items);
            }
            page_token = next;
        }
        Ok(items)
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Jira)?;
        if !is_issue_key(&item.external_id) {
            return Err(IntakeError::Invalid(format!(
                "not a Jira issue key: {}",
                item.external_id
            )));
        }
        let url = format!(
            "{}/rest/api/3/issue/{}/comment",
            self.base_url, item.external_id
        );
        let payload = json!({ "body": adf_paragraphs(body) });
        let request = HttpRequest::post_json(url, &payload)
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        send_checked(self.client.as_ref(), SERVICE, request, &self.retry).await?;
        Ok(())
    }
}

fn about_the_query(error: IntakeError) -> IntakeError {
    match error {
        IntakeError::Refused {
            service,
            status: 400,
            reason,
        } => IntakeError::Refused {
            service,
            status: 400,
            reason: format!(
                "{}. Check the JQL in Settings, Sources.",
                reason.trim_end_matches('.')
            ),
        },
        other => other,
    }
}

impl JiraSource {
    /// Jira answers a search with a wrong login as one that found nothing.
    async fn check_login(&self) -> Result<(), IntakeError> {
        let request = HttpRequest::get(format!("{}/rest/api/3/myself", self.base_url))
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        match self.client.send(request).await?.status {
            401 => Err(IntakeError::Login { service: SERVICE }),
            _ => Ok(()),
        }
    }

    fn parse_issue(&self, issue: &Value) -> Result<SourceItem, IntakeError> {
        let key = issue["key"]
            .as_str()
            .filter(|k| is_issue_key(k))
            .ok_or_else(|| IntakeError::BadResponse {
                service: SERVICE,
                message: "issue without a valid key".into(),
            })?;
        let fields = &issue["fields"];
        let updated_at = fields["updated"]
            .as_str()
            .and_then(parse_jira_time)
            .unwrap_or_else(Utc::now);
        Ok(SourceItem {
            id: format!("jira:{key}"),
            source: SourceKind::Jira,
            external_id: key.to_string(),
            url: format!("{}/browse/{key}", self.base_url),
            title: fields["summary"].as_str().unwrap_or("").to_string(),
            body: adf_to_text(&fields["description"]),
            status: fields["status"]["name"].as_str().unwrap_or("").to_string(),
            seen: false,
            dismissed: false,
            changes: Vec::new(),
            session_id: None,
            detail: None,
            updated_at,
        })
    }
}

/// Jira timestamps look like `2024-05-01T10:00:00.000+0200`.
fn parse_jira_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.3f%z")
        .or_else(|_| DateTime::parse_from_rfc3339(text))
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// `PROJ-123`: guards the URL path against injected segments.
fn is_issue_key(key: &str) -> bool {
    let Some((project, number)) = key.rsplit_once('-') else {
        return false;
    };
    !project.is_empty()
        && project
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// Flattens an Atlassian Document Format value to plain text.
pub fn adf_to_text(node: &Value) -> String {
    let mut out = String::new();
    flatten_adf(node, &mut out);
    out.trim().to_string()
}

fn flatten_adf(node: &Value, out: &mut String) {
    // Jira Server style descriptions and v2 responses are plain strings.
    if let Some(text) = node.as_str() {
        out.push_str(text);
        return;
    }
    let kind = node["type"].as_str().unwrap_or("");
    match kind {
        "text" => out.push_str(node["text"].as_str().unwrap_or("")),
        "hardBreak" => out.push('\n'),
        "mention" => out.push_str(node["attrs"]["text"].as_str().unwrap_or("")),
        "inlineCard" => out.push_str(node["attrs"]["url"].as_str().unwrap_or("")),
        "emoji" => out.push_str(node["attrs"]["text"].as_str().unwrap_or("")),
        _ => {
            for child in node["content"].as_array().into_iter().flatten() {
                flatten_adf(child, out);
            }
            let block = matches!(
                kind,
                "paragraph" | "heading" | "listItem" | "codeBlock" | "blockquote" | "tableRow"
            );
            if block && !out.ends_with('\n') {
                out.push('\n');
            }
        }
    }
}

fn adf_paragraphs(text: &str) -> Value {
    let content: Vec<Value> = text
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|paragraph| {
            let mut nodes = Vec::new();
            for (i, line) in paragraph.lines().enumerate() {
                if i > 0 {
                    nodes.push(json!({"type": "hardBreak"}));
                }
                if !line.is_empty() {
                    nodes.push(json!({"type": "text", "text": line}));
                }
            }
            json!({"type": "paragraph", "content": nodes})
        })
        .collect();
    json!({"type": "doc", "version": 1, "content": content})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpResponse};

    fn issue(key: &str, summary: &str) -> Value {
        json!({
            "key": key,
            "fields": {
                "summary": summary,
                "status": {"name": "In Progress"},
                "updated": "2024-05-01T10:00:00.000+0200",
                "description": {"type": "doc", "version": 1, "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": "first"}]},
                    {"type": "paragraph", "content": [
                        {"type": "text", "text": "second "},
                        {"type": "mention", "attrs": {"text": "@bob"}}]}
                ]}
            }
        })
    }

    fn source(fake: Arc<FakeHttp>) -> JiraSource {
        JiraSource::new(
            fake,
            "https://example.atlassian.net/",
            "me@example.com",
            Token::new("tok-secret"),
            "assignee = currentUser()",
        )
        .unwrap()
    }

    #[tokio::test]
    async fn poll_uses_enhanced_search_and_follows_next_page_token() {
        let fake = Arc::new(FakeHttp::new(|req| {
            let body = req.body_json().unwrap();
            if body.get("nextPageToken").is_none() {
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-1", "one")], "nextPageToken": "p2", "isLast": false}),
                )
            } else {
                assert_eq!(body["nextPageToken"], "p2");
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-2", "two")], "isLast": true}),
                )
            }
        }));
        let items = source(fake.clone()).poll().await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].external_id, "DO-1");
        assert_eq!(items[0].url, "https://example.atlassian.net/browse/DO-1");
        assert_eq!(items[0].status, "In Progress");
        assert_eq!(items[0].body, "first\nsecond @bob");
        assert_eq!(
            items[0].updated_at.to_rfc3339(),
            "2024-05-01T08:00:00+00:00"
        );
        let requests = fake.requests();
        assert!(requests[0].url.ends_with("/rest/api/3/search/jql"));
        assert_eq!(
            requests[0].body_json().unwrap()["jql"],
            "assignee = currentUser()"
        );
        assert!(requests[0].body_json().unwrap()["fields"].is_array());
    }

    #[tokio::test]
    async fn token_only_appears_in_authorization_header() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
        }));
        source(fake.clone()).poll().await.unwrap();
        let request = &fake.requests()[0];
        assert!(!request.url.contains("tok-secret"));
        assert!(!String::from_utf8_lossy(request.body.as_ref().unwrap()).contains("tok-secret"));
        let auth = request.header_value("authorization").unwrap();
        let encoded = auth.strip_prefix("Basic ").unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(decoded, b"me@example.com:tok-secret");
    }

    #[tokio::test]
    async fn repeated_page_token_does_not_loop_forever() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(
                200,
                &json!({"issues": [issue("DO-1", "x")], "nextPageToken": "same", "isLast": false}),
            )
        }));
        let items = source(fake.clone()).poll().await.unwrap();
        assert_eq!(fake.requests().len(), 2);
        assert_eq!(items.len(), 2);
    }

    #[tokio::test]
    async fn poll_retries_on_429() {
        let first = std::sync::atomic::AtomicBool::new(true);
        let fake = Arc::new(FakeHttp::new(move |_| {
            if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                HttpResponse::json(429, &json!({})).with_header("Retry-After", "0")
            } else {
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-1", "x")], "isLast": true}),
                )
            }
        }));
        assert_eq!(source(fake.clone()).poll().await.unwrap().len(), 1);
        assert_eq!(fake.requests().len(), 2);
    }

    #[tokio::test]
    async fn comment_posts_adf_to_issue() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(201, &json!({"id": "1"}))
        }));
        let src = source(fake.clone());
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        src.comment(&item, "done\n\n🤖 via Switchyard")
            .await
            .unwrap();
        let request = &fake.requests()[0];
        assert_eq!(
            request.url,
            "https://example.atlassian.net/rest/api/3/issue/DO-7/comment"
        );
        let body = request.body_json().unwrap();
        assert_eq!(body["body"]["type"], "doc");
        assert_eq!(
            adf_to_text(&body["body"]),
            "done\n\n🤖 via Switchyard".replace("\n\n", "\n")
        );
    }

    #[tokio::test]
    async fn comment_rejects_keys_that_could_alter_the_path() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(201, &json!({}))));
        let src = source(fake.clone());
        let mut item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        item.external_id = "DO-7/../../x".into();
        assert!(src.comment(&item, "x").await.is_err());
        assert!(fake.requests().is_empty());
    }

    #[tokio::test]
    async fn a_refused_query_says_what_jira_said() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(
                400,
                &json!({"errorMessages": ["Error in the JQL Query: x"]}),
            )
        }));
        let error = source(fake).poll().await.unwrap_err().to_string();
        assert_eq!(
            error,
            "jira returned HTTP 400: Error in the JQL Query: x. Check the JQL in Settings, Sources."
        );
    }

    /// With a wrong login Jira finds nothing and reports no error.
    #[tokio::test]
    async fn an_empty_answer_to_a_wrong_login_is_an_error() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.ends_with("/rest/api/3/myself") {
                assert!(req.header_value("authorization").is_some());
                HttpResponse::json(401, &json!({}))
            } else {
                HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
            }
        }));
        let error = source(fake).poll().await.unwrap_err().to_string();
        assert!(
            error.contains("did not accept the email or the token"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn an_empty_answer_to_a_good_login_is_no_error() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
        }));
        assert!(source(fake).poll().await.unwrap().is_empty());
    }

    #[test]
    fn rejects_non_https_base_url() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
        assert!(JiraSource::new(fake, "http://x", "a", Token::new("t"), "j").is_err());
    }
}
