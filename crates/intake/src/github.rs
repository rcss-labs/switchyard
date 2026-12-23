//! GitHub intake: PRs requesting my review, my PRs with failing checks or
//! review comments, and issues assigned to me.

use crate::error::IntakeError;
use crate::http::{send_checked, HttpClient, HttpRequest, HttpResponse, RetryPolicy};
use crate::source::{ensure_kind, Source, Token};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use switchyard_proto::model::{SourceItem, SourceKind};

const SERVICE: &str = "github";
const MAX_PAGES: usize = 10;
pub const DEFAULT_API_BASE: &str = "https://api.github.com";

pub struct GithubSource {
    client: Arc<dyn HttpClient>,
    api_base: String,
    token: Token,
    retry: RetryPolicy,
}

impl GithubSource {
    pub fn new(client: Arc<dyn HttpClient>, token: Token) -> Self {
        Self::with_api_base(client, token, DEFAULT_API_BASE).expect("default base is https")
    }

    /// `api_base` is `https://api.github.com` or a GitHub Enterprise API root.
    pub fn with_api_base(
        client: Arc<dyn HttpClient>,
        token: Token,
        api_base: &str,
    ) -> Result<Self, IntakeError> {
        let api_base = api_base.trim().trim_end_matches('/').to_string();
        if !api_base.starts_with("https://") {
            return Err(IntakeError::Config(
                "github API base must start with https://".into(),
            ));
        }
        Ok(Self {
            client,
            api_base,
            token,
            retry: RetryPolicy::default(),
        })
    }

    fn request(&self, request: HttpRequest) -> HttpRequest {
        request
            .header("Authorization", format!("Bearer {}", self.token.expose()))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn get(&self, url: &str) -> Result<HttpResponse, IntakeError> {
        // Never send the token to a host other than the configured API root.
        if !url.starts_with(&format!("{}/", self.api_base)) {
            return Err(IntakeError::Invalid(
                "refusing to send credentials to a foreign host".into(),
            ));
        }
        send_checked(
            self.client.as_ref(),
            SERVICE,
            self.request(HttpRequest::get(url)),
            &self.retry,
        )
        .await
    }

    /// Follows `Link: rel="next"` and collects `items_key` (or the root array).
    async fn get_all(
        &self,
        first_url: String,
        items_key: Option<&str>,
    ) -> Result<Vec<Value>, IntakeError> {
        let mut url = Some(first_url);
        let mut out = Vec::new();
        for _ in 0..MAX_PAGES {
            let Some(current) = url.take() else { break };
            let response = self.get(&current).await?;
            let page = response.parse_json(SERVICE)?;
            let list = match items_key {
                Some(key) => page[key].as_array(),
                None => page.as_array(),
            };
            out.extend(list.cloned().unwrap_or_default());
            url = response.header("link").and_then(next_link);
        }
        Ok(out)
    }

    async fn own_pr_item(&self, issue: &Value) -> Result<Option<SourceItem>, IntakeError> {
        let Some((repo, number)) = repo_and_number(issue, &self.api_base) else {
            return Ok(None);
        };
        let pull = self
            .get(&format!("{}/repos/{repo}/pulls/{number}", self.api_base))
            .await?
            .parse_json(SERVICE)?;
        let review_comments = pull["review_comments"].as_u64().unwrap_or(0);
        let mut failing = false;
        if let Some(sha) = pull["head"]["sha"].as_str().filter(|s| is_hex(s)) {
            let runs = self
                .get(&format!(
                    "{}/repos/{repo}/commits/{sha}/check-runs?per_page=100",
                    self.api_base
                ))
                .await?
                .parse_json(SERVICE)?;
            failing = runs["check_runs"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|run| matches!(run["conclusion"].as_str(), Some("failure" | "timed_out")));
            if !failing {
                // Legacy commit statuses (external CI) are not check runs.
                let combined = self
                    .get(&format!(
                        "{}/repos/{repo}/commits/{sha}/status",
                        self.api_base
                    ))
                    .await?
                    .parse_json(SERVICE)?;
                failing = matches!(combined["state"].as_str(), Some("failure" | "error"));
            }
        }
        if !failing && review_comments == 0 {
            return Ok(None);
        }
        let mut parts = Vec::new();
        if failing {
            parts.push("checks failing".to_string());
        }
        if review_comments > 0 {
            parts.push(format!("{review_comments} review comments"));
        }
        Ok(Some(item_from_issue(
            issue,
            &repo,
            number,
            &parts.join(", "),
        )))
    }
}

#[async_trait]
impl Source for GithubSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Github
    }

    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let mut items: Vec<SourceItem> = Vec::new();

        let review = self
            .get_all(
                format!(
                    "{}/search/issues?q=is%3Apr+is%3Aopen+archived%3Afalse+review-requested%3A%40me&per_page=50",
                    self.api_base
                ),
                Some("items"),
            )
            .await?;
        for issue in &review {
            if let Some((repo, number)) = repo_and_number(issue, &self.api_base) {
                items.push(item_from_issue(issue, &repo, number, "review requested"));
            }
        }

        let mine = self
            .get_all(
                format!(
                    "{}/search/issues?q=is%3Apr+is%3Aopen+archived%3Afalse+author%3A%40me&per_page=50",
                    self.api_base
                ),
                Some("items"),
            )
            .await?;
        for issue in &mine {
            if let Some(item) = self.own_pr_item(issue).await? {
                items.push(item);
            }
        }

        let assigned = self
            .get_all(
                format!(
                    "{}/issues?filter=assigned&state=open&per_page=50",
                    self.api_base
                ),
                None,
            )
            .await?;
        for issue in &assigned {
            // The issues endpoint also lists PRs; those are covered above.
            if issue.get("pull_request").is_some() {
                continue;
            }
            if let Some((repo, number)) = repo_and_number(issue, &self.api_base) {
                items.push(item_from_issue(issue, &repo, number, "assigned"));
            }
        }

        let mut seen = HashSet::new();
        items.retain(|item| seen.insert(item.external_id.clone()));
        Ok(items)
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Github)?;
        let (repo, number) = parse_external_id(&item.external_id).ok_or_else(|| {
            IntakeError::Invalid(format!("not a GitHub reference: {}", item.external_id))
        })?;
        let url = format!("{}/repos/{repo}/issues/{number}/comments", self.api_base);
        let request = self.request(HttpRequest::post_json(url, &json!({ "body": body })));
        send_checked(self.client.as_ref(), SERVICE, request, &self.retry).await?;
        Ok(())
    }
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn valid_name(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `owner/repo#123`
fn parse_external_id(external_id: &str) -> Option<(String, u64)> {
    let (repo, number) = external_id.rsplit_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    if !valid_name(owner) || !valid_name(name) {
        return None;
    }
    Some((repo.to_string(), number.parse().ok()?))
}

/// Derives `owner/repo` from the API-provided `repository_url`, checking that
/// it points into our API root.
fn repo_and_number(issue: &Value, api_base: &str) -> Option<(String, u64)> {
    let repo_url = issue["repository_url"].as_str()?;
    let repo = repo_url.strip_prefix(&format!("{api_base}/repos/"))?;
    let (owner, name) = repo.split_once('/')?;
    if !valid_name(owner) || !valid_name(name) {
        return None;
    }
    Some((repo.to_string(), issue["number"].as_u64()?))
}

fn item_from_issue(issue: &Value, repo: &str, number: u64, status: &str) -> SourceItem {
    let external_id = format!("{repo}#{number}");
    SourceItem {
        id: format!("github:{external_id}"),
        source: SourceKind::Github,
        url: issue["html_url"].as_str().unwrap_or("").to_string(),
        title: issue["title"].as_str().unwrap_or("").to_string(),
        body: issue["body"].as_str().unwrap_or("").to_string(),
        status: status.to_string(),
        external_id,
        seen: false,
        dismissed: false,
        changes: Vec::new(),
        session_id: None,
        detail: None,
        updated_at: issue["updated_at"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
    }
}

/// Extracts the `rel="next"` URL from a `Link` header.
fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let (url, params) = part.split_once(';')?;
        if !params.contains("rel=\"next\"") {
            return None;
        }
        Some(
            url.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_string(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::FakeHttp;

    const API: &str = "https://api.github.com";

    fn issue(repo: &str, number: u64, title: &str, extra: Value) -> Value {
        let mut value = json!({
            "number": number,
            "title": title,
            "body": "body",
            "html_url": format!("https://github.com/{repo}/pull/{number}"),
            "repository_url": format!("{API}/repos/{repo}"),
            "updated_at": "2024-05-01T10:00:00Z",
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            value[k] = v.clone();
        }
        value
    }

    fn router(req: &HttpRequest) -> HttpResponse {
        let url = req.url.as_str();
        if url.contains("review-requested") {
            if url.contains("page=2") {
                HttpResponse::json(
                    200,
                    &json!({"items": [issue("o/r", 2, "review two", json!({}))]}),
                )
            } else {
                HttpResponse::json(200, &json!({"items": [issue("o/r", 1, "review one", json!({}))]}))
                    .with_header("Link", &format!("<{API}/search/issues?q=x&page=2&review-requested>; rel=\"next\", <{API}/x>; rel=\"last\""))
            }
        } else if url.contains("author%3A%40me") {
            HttpResponse::json(
                200,
                &json!({"items": [
                    issue("o/r", 10, "failing", json!({})),
                    issue("o/r", 11, "green", json!({})),
                    issue("o/r", 12, "legacy status only", json!({})),
                ]}),
            )
        } else if url.ends_with("/pulls/10") {
            HttpResponse::json(
                200,
                &json!({"review_comments": 2, "head": {"sha": "abc123"}}),
            )
        } else if url.ends_with("/pulls/11") {
            HttpResponse::json(
                200,
                &json!({"review_comments": 0, "head": {"sha": "def456"}}),
            )
        } else if url.contains("/commits/abc123/status") || url.contains("/commits/def456/status") {
            HttpResponse::json(200, &json!({"state": "success"}))
        } else if url.contains("/commits/feed01/status") {
            HttpResponse::json(200, &json!({"state": "failure"}))
        } else if url.contains("/commits/feed01/check-runs") {
            HttpResponse::json(200, &json!({"check_runs": [{"conclusion": "success"}]}))
        } else if url.ends_with("/pulls/12") {
            HttpResponse::json(
                200,
                &json!({"review_comments": 0, "head": {"sha": "feed01"}}),
            )
        } else if url.contains("/commits/abc123/check-runs") {
            HttpResponse::json(
                200,
                &json!({"check_runs": [{"conclusion": "success"}, {"conclusion": "failure"}]}),
            )
        } else if url.contains("/commits/def456/check-runs") {
            HttpResponse::json(200, &json!({"check_runs": [{"conclusion": "success"}]}))
        } else if url.contains("/issues?filter=assigned") {
            HttpResponse::json(
                200,
                &json!([
                    issue("o/r", 20, "an issue", json!({})),
                    issue("o/r", 10, "a pr", json!({"pull_request": {}})),
                ]),
            )
        } else {
            HttpResponse::json(404, &json!({}))
        }
    }

    fn source(fake: Arc<FakeHttp>) -> GithubSource {
        GithubSource::new(fake, Token::new("ghp_secret"))
    }

    #[tokio::test]
    async fn poll_collects_review_requests_failing_prs_and_assigned_issues() {
        let fake = Arc::new(FakeHttp::new(router));
        let items = source(fake.clone()).poll().await.unwrap();
        let ids: Vec<_> = items.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(ids, ["o/r#1", "o/r#2", "o/r#10", "o/r#12", "o/r#20"]);
        assert_eq!(items[0].status, "review requested");
        assert_eq!(items[2].status, "checks failing, 2 review comments");
        assert_eq!(items[3].status, "checks failing");
        assert_eq!(items[4].status, "assigned");
        assert_eq!(items[4].id, "github:o/r#20");
    }

    #[tokio::test]
    async fn token_is_only_in_authorization_header() {
        let fake = Arc::new(FakeHttp::new(router));
        source(fake.clone()).poll().await.unwrap();
        for request in fake.requests() {
            assert!(!request.url.contains("ghp_secret"));
            assert_eq!(
                request.header_value("authorization"),
                Some("Bearer ghp_secret")
            );
        }
    }

    #[tokio::test]
    async fn foreign_next_link_is_not_followed_with_credentials() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"items": []}))
                .with_header("Link", "<https://evil.example/steal>; rel=\"next\"")
        }));
        let err = source(fake.clone()).poll().await.unwrap_err();
        assert!(matches!(err, IntakeError::Invalid(_)));
        assert!(fake.requests().iter().all(|r| r.url.starts_with(API)));
    }

    #[tokio::test]
    async fn comment_posts_to_issue_comments_endpoint() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(201, &json!({}))));
        let src = source(fake.clone());
        let item = item_from_issue(&issue("o/r", 5, "t", json!({})), "o/r", 5, "x");
        src.comment(&item, "hello").await.unwrap();
        let request = &fake.requests()[0];
        assert_eq!(request.url, format!("{API}/repos/o/r/issues/5/comments"));
        assert_eq!(request.body_json().unwrap()["body"], "hello");
    }

    #[tokio::test]
    async fn comment_rejects_malformed_reference() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(201, &json!({}))));
        let src = source(fake.clone());
        let mut item = item_from_issue(&issue("o/r", 5, "t", json!({})), "o/r", 5, "x");
        item.external_id = "o/../admin#5".into();
        assert!(src.comment(&item, "x").await.is_err());
        assert!(fake.requests().is_empty());
    }
}
