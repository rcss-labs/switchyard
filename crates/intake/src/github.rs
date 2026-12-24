//! GitHub intake: PRs requesting my review, my PRs with failing checks or
//! review comments, and issues assigned to me.

use crate::error::{first_read, IntakeError};
use crate::http::{
    send_checked, send_write, HttpClient, HttpRequest, HttpResponse, Method, RetryPolicy,
};
use crate::markdown;
use crate::source::{day, ensure_kind, Source, Token};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use switchyard_proto::model::{
    ActionInput, ItemAction, ItemChip, ItemComment, ItemDetail, ItemFact, ItemLink, ItemSection,
    SourceItem, SourceKind, Tone,
};

const SERVICE: &str = "github";
const MAX_PAGES: usize = 10;
const COMMENTS: usize = 30;
/// Own pull requests read at the same time; GitHub slows down who asks for too much at once.
const AT_ONCE: usize = 8;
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

    /// One part of an own pull request. A part that is refused or fails is `None`, so that the
    /// rest of the poll stands; a refused login fails the whole.
    async fn part(&self, path: &str) -> Result<Option<Value>, IntakeError> {
        let answer = self.get(&format!("{}/{path}", self.api_base)).await;
        match answer.and_then(|response| response.parse_json(SERVICE)) {
            Ok(value) => Ok(Some(value)),
            Err(
                error @ (IntakeError::Status { status: 401, .. }
                | IntakeError::Refused { status: 401, .. }),
            ) => Err(error),
            Err(error) => {
                tracing::debug!("{path} was not read: {error}");
                Ok(None)
            }
        }
    }

    async fn own_pr_item(&self, issue: &Value) -> Result<Option<SourceItem>, IntakeError> {
        let Some((repo, number)) = repo_and_number(issue, &self.api_base) else {
            return Ok(None);
        };
        let Some(pull) = self.part(&format!("repos/{repo}/pulls/{number}")).await? else {
            return Ok(None);
        };
        let review_comments = pull["review_comments"].as_u64().unwrap_or(0);
        let mut failing = false;
        if let Some(sha) = pull["head"]["sha"].as_str().filter(|s| is_hex(s)) {
            let runs = self
                .part(&format!(
                    "repos/{repo}/commits/{sha}/check-runs?per_page=100"
                ))
                .await?;
            failing = runs.iter().any(|runs| {
                let mut runs = runs["check_runs"].as_array().into_iter().flatten();
                runs.any(run_failed)
            });
            if !failing {
                // Legacy commit statuses (external CI) are not check runs.
                let combined = self
                    .part(&format!("repos/{repo}/commits/{sha}/status"))
                    .await?;
                failing = combined.is_some_and(|combined| {
                    matches!(combined["state"].as_str(), Some("failure" | "error"))
                });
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
        // Each takes up to three requests. One after another they took longer than an app waits.
        let own: Vec<Option<SourceItem>> = stream::iter(mine)
            .map(|issue| async move { self.own_pr_item(&issue).await })
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        items.extend(own.into_iter().flatten());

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

    async fn detail(&self, item: &SourceItem) -> Result<SourceItem, IntakeError> {
        let (repo, number) = reference(item)?;
        let of_pull = is_pull_url(&item.url);
        let kind = if of_pull { "pulls" } else { "issues" };
        let found = self
            .get(&format!("{}/repos/{repo}/{kind}/{number}", self.api_base))
            .await?
            .parse_json(SERVICE)?;
        let mut detail = if of_pull {
            self.pull_layout(&repo, number, &item.status, &found)
                .await?
        } else {
            self.issue_layout(&repo, number, &found).await?
        };
        detail.actions = self.actions(&repo, of_pull, &found).await;
        detail.revision = of_pull
            .then(|| found["head"]["sha"].as_str().map(str::to_string))
            .flatten();
        let text = |field: &str| found[field].as_str().unwrap_or("");
        let mut read = item.clone();
        if !text("title").is_empty() {
            read.title = text("title").to_string();
        }
        read.body = markdown::from_html(text("body"));
        read.updated_at = time(&found["updated_at"]).unwrap_or(item.updated_at);
        read.detail = Some(detail);
        Ok(read)
    }

    async fn act(&self, item: &SourceItem, action: &str, value: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Github)?;
        let (repo, number) = reference(item)?;
        let of_pull = is_pull_url(&item.url);
        let issue_url = format!("{}/repos/{repo}/issues/{number}", self.api_base);
        let pull_url = format!("{}/repos/{repo}/pulls/{number}", self.api_base);
        let declined = |words: &str| Err(IntakeError::Declined(words.to_string()));
        let needs_value = || match value {
            "" => Err(IntakeError::Invalid(format!("{action} needs a value"))),
            _ => Ok(()),
        };
        let on = format!(
            "{} of {repo}",
            if of_pull { "pull requests" } else { "issues" }
        );
        match action {
            "comment" => self.comment(item, value).await,
            "approve" | "request_changes" if of_pull => {
                let approve = action == "approve";
                if !approve {
                    needs_value()?;
                }
                let seen = item.detail.as_ref().and_then(|d| d.revision.as_deref());
                let Some(seen) = seen else {
                    return declined("Open the pull request again before you review it.");
                };
                let reviews = format!("{pull_url}/reviews?per_page=100");
                let (pull, me, reviews) = first_read(async {
                    Ok((
                        self.read(&pull_url).await?,
                        self.login().await?,
                        self.get_all(reviews, None).await?,
                    ))
                })
                .await?;
                if let Some(state) = ended(&pull) {
                    return declined(&format!("The pull request was {state} meanwhile."));
                }
                if pull["user"]["login"].as_str() == Some(&me) {
                    return declined("GitHub takes no review of your own pull request.");
                }
                if pull["head"]["sha"].as_str() != Some(seen) {
                    return declined(
                        "New commits were pushed since you opened this. Look at them first.",
                    );
                }
                if approve && approved(&reviews, &me, seen) {
                    return declined("You approved this commit already.");
                }
                let event = if approve {
                    "APPROVE"
                } else {
                    "REQUEST_CHANGES"
                };
                let mut body = json!({ "event": event, "commit_id": seen });
                if !value.is_empty() {
                    body["body"] = json!(value);
                }
                self.write(Method::Post, format!("{pull_url}/reviews"), &body, &on)
                    .await?;
                Ok(())
            }
            "ready" if of_pull => {
                let pull = first_read(self.read(&pull_url)).await?;
                if let Some(state) = ended(&pull) {
                    return declined(&format!("The pull request was {state} meanwhile."));
                }
                if pull["draft"] != true {
                    return declined("The pull request is no longer a draft.");
                }
                let id = pull["node_id"].as_str().unwrap_or("");
                self.ready(id, &on).await
            }
            "close" | "reopen" if !of_pull => {
                let state = if action == "close" { "closed" } else { "open" };
                if first_read(self.read(&issue_url)).await?["state"] == state {
                    let done = if state == "closed" { "closed" } else { "open" };
                    return declined(&format!("The issue is already {done}."));
                }
                self.write(Method::Patch, issue_url, &json!({ "state": state }), &on)
                    .await?;
                Ok(())
            }
            "assign_me" if !of_pull => {
                let me = first_read(self.login()).await?;
                let url = format!("{issue_url}/assignees");
                let answer = self
                    .write(Method::Post, url, &json!({ "assignees": [me] }), &on)
                    .await?;
                // GitHub drops whom the token may not assign and still says yes.
                match has_assignee(&answer.parse_json(SERVICE)?, &me) {
                    true => Ok(()),
                    false => declined("GitHub did not assign you: you have no right to here."),
                }
            }
            _ => Err(IntakeError::Invalid(format!("no such action: {action}"))),
        }
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Github)?;
        let (repo, number) = reference(item)?;
        if body.is_empty() {
            return Err(IntakeError::Invalid("comment needs a value".into()));
        }
        let url = format!("{}/repos/{repo}/issues/{number}/comments", self.api_base);
        let kind = match is_pull_url(&item.url) {
            true => "pull requests",
            false => "issues",
        };
        let on = format!("{kind} of {repo}");
        self.write(Method::Post, url, &json!({ "body": body }), &on)
            .await?;
        Ok(())
    }
}

const ARCHIVED: &str = "This repository is archived: nothing can be changed in it.";

fn may_not(on: &str) -> IntakeError {
    IntakeError::Declined(format!(
        "Your GitHub token may not do this. It needs write access to {on}."
    ))
}

/// GitHub's refusals of a write, which name neither the right nor the place, in plain words.
fn explained(error: IntakeError, on: &str) -> IntakeError {
    match &error {
        IntakeError::Refused {
            status: 403,
            reason,
            ..
        } if reason.contains("archived") => IntakeError::Declined(ARCHIVED.into()),
        IntakeError::Status {
            status: 403 | 404, ..
        }
        | IntakeError::Refused {
            status: 403 | 404, ..
        } => may_not(on),
        _ => error,
    }
}

/// Whether the last word of `login` on the pull request approves the commit `sha`.
fn approved(reviews: &[Value], login: &str, sha: &str) -> bool {
    let last = reviews.iter().rev().find(|r| {
        let state = r["state"].as_str();
        r["user"]["login"] == login
            && matches!(state, Some("APPROVED" | "CHANGES_REQUESTED" | "DISMISSED"))
    });
    last.is_some_and(|r| r["state"] == "APPROVED" && r["commit_id"] == sha)
}

/// "merged" or "closed", for a pull request that is over.
fn ended(pull: &Value) -> Option<&'static str> {
    if pull["merged"] == true {
        Some("merged")
    } else {
        (pull["state"] == "closed").then_some("closed")
    }
}

fn has_assignee(issue: &Value, login: &str) -> bool {
    let assignees = issue["assignees"].as_array();
    assignees.into_iter().flatten().any(|a| a["login"] == login)
}

impl GithubSource {
    async fn read(&self, url: &str) -> Result<Value, IntakeError> {
        self.get(url).await?.parse_json(SERVICE)
    }

    async fn write(
        &self,
        method: Method,
        url: String,
        body: &Value,
        on: &str,
    ) -> Result<HttpResponse, IntakeError> {
        let request = self.request(HttpRequest::json(method, url, body));
        send_write(self.client.as_ref(), SERVICE, request, &self.retry)
            .await
            .map_err(|e| explained(e, on))
    }

    /// Who the token belongs to.
    async fn login(&self) -> Result<String, IntakeError> {
        let me = self.read(&format!("{}/user", self.api_base)).await?;
        me["login"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| IntakeError::BadResponse {
                service: SERVICE,
                message: "no login".into(),
            })
    }

    /// REST cannot end a draft; the GraphQL API can.
    async fn ready(&self, id: &str, on: &str) -> Result<(), IntakeError> {
        let url = match self.api_base.strip_suffix("/v3") {
            Some(enterprise) => format!("{enterprise}/graphql"),
            None => format!("{}/graphql", self.api_base),
        };
        let query = "mutation($id: ID!) { markPullRequestReadyForReview(\
                     input: {pullRequestId: $id}) { pullRequest { isDraft } } }";
        let body = json!({"query": query, "variables": {"id": id}});
        let answer = self
            .write(Method::Post, url, &body, on)
            .await?
            .parse_json(SERVICE)?;
        let errors = answer["errors"].as_array().into_iter().flatten();
        let words: Vec<&str> = errors.filter_map(|e| e["message"].as_str()).collect();
        if words.iter().any(|w| w.contains("not accessible")) {
            return Err(may_not(on));
        }
        match words.is_empty() {
            true => Ok(()),
            false => Err(IntakeError::Declined(words.join(" "))),
        }
    }

    /// What can be done to a pull request or issue as it was just read.
    async fn actions(&self, repo: &str, of_pull: bool, found: &Value) -> Vec<ItemAction> {
        let repo_url = format!("{}/repos/{repo}", self.api_base);
        let (me, rights) = tokio::join!(self.login(), self.read(&repo_url));
        let me = me.ok();
        // Unknown rights are taken as given: GitHub then says no when they are used.
        let rights = rights.unwrap_or_default();
        let archived = rights["archived"] == true;
        let own = me.as_deref().map(|me| found["user"]["login"] == me);
        let action = |id: &str, label: &str, input| ItemAction {
            id: id.into(),
            label: label.into(),
            input,
            ..Default::default()
        };
        let mut actions = Vec::new();
        if of_pull {
            if ended(found).is_none() {
                match own {
                    Some(true) if found["draft"] == true => {
                        actions.push(action("ready", "Ready for review", ActionInput::None));
                    }
                    Some(false) => actions.extend([
                        action("approve", "Approve", ActionInput::OptionalText),
                        action("request_changes", "Request changes", ActionInput::Text),
                    ]),
                    _ => {}
                }
            }
        } else {
            let permissions = &rights["permissions"];
            let may = permissions["push"] != false || permissions["triage"] == true;
            let blocked = |words: &str| Some(format!("You have no right to {words} here."));
            let closed = found["state"] == "closed";
            let (id, label) = match closed {
                true => ("reopen", "Reopen"),
                false => ("close", "Close"),
            };
            actions.push(ItemAction {
                blocked: match may || own == Some(true) {
                    true => None,
                    false => blocked("close or reopen issues"),
                },
                ..action(id, label, ActionInput::None)
            });
            if me.is_some_and(|me| !has_assignee(found, &me)) {
                actions.push(ItemAction {
                    blocked: (!may).then(|| blocked("assign issues")).flatten(),
                    ..action("assign_me", "Assign to me", ActionInput::None)
                });
            }
        }
        actions.push(action("comment", "Comment", ActionInput::Text));
        if archived {
            for action in &mut actions {
                action.blocked = Some(ARCHIVED.into());
            }
        }
        actions
    }
}

/// A part of an item that the token may not read is left out; any other failure fails the whole.
fn allowed(
    part: Result<Vec<Value>, IntakeError>,
    denied: &mut bool,
) -> Result<Vec<Value>, IntakeError> {
    match part {
        Err(IntakeError::Status { status, .. } | IntakeError::Refused { status, .. })
            if status == 403 || status == 404 =>
        {
            *denied = true;
            Ok(Vec::new())
        }
        other => other,
    }
}

fn unreadable(what: &str) -> String {
    format!("{what} could not be read: this token has no permission for them")
}

impl GithubSource {
    async fn pull_layout(
        &self,
        repo: &str,
        number: u64,
        why: &str,
        pull: &Value,
    ) -> Result<ItemDetail, IntakeError> {
        let api = &self.api_base;
        let sha = pull["head"]["sha"].as_str().filter(|s| is_hex(s));
        let commit = |what: &str, key: &'static str| {
            let url =
                sha.map(|sha| format!("{api}/repos/{repo}/commits/{sha}/{what}?per_page=100"));
            async move {
                match url {
                    Some(url) => self.get_all(url, Some(key)).await,
                    None => Ok(Vec::new()),
                }
            }
        };
        let list =
            |path: String| self.get_all(format!("{api}/repos/{repo}/{path}?per_page=100"), None);
        let (runs, statuses, reviews, on_lines, comments) = tokio::join!(
            commit("check-runs", "check_runs"),
            commit("status", "statuses"),
            list(format!("pulls/{number}/reviews")),
            list(format!("pulls/{number}/comments")),
            list(format!("issues/{number}/comments")),
        );

        let mut checks_denied = false;
        let runs = allowed(runs, &mut checks_denied)?;
        let statuses = allowed(statuses, &mut checks_denied)?;
        let (checks, failing) = checks_section(&runs, &statuses, checks_denied);

        let mut talk_denied = false;
        let reviews = allowed(reviews, &mut talk_denied)?;
        let on_lines = allowed(on_lines, &mut talk_denied)?;
        let comments = allowed(comments, &mut talk_denied)?;

        let mut talk: Vec<ItemComment> = Vec::new();
        for review in &reviews {
            let state = review["state"].as_str().unwrap_or("");
            let markdown = markdown::from_html(review["body"].as_str().unwrap_or(""));
            // A review that only holds comments on lines says nothing of its own.
            if state == "PENDING" || (state == "COMMENTED" && markdown.is_empty()) {
                continue;
            }
            talk.push(ItemComment {
                chip: Some(match state {
                    "APPROVED" => chip("Approved", Tone::Good),
                    "CHANGES_REQUESTED" => chip("Changes requested", Tone::Bad),
                    "DISMISSED" => chip("Dismissed", Tone::Neutral),
                    _ => chip("Commented", Tone::Neutral),
                }),
                markdown,
                at: time(&review["submitted_at"]),
                ..comment_of(review)
            });
        }
        for comment in &on_lines {
            let line = comment["line"]
                .as_u64()
                .or_else(|| comment["original_line"].as_u64());
            let place = comment["path"].as_str().map(|path| match line {
                Some(line) => format!("{path}, line {line}"),
                None => path.to_string(),
            });
            talk.push(ItemComment {
                place,
                ..comment_of(comment)
            });
        }
        talk.extend(comments.iter().map(comment_of));
        let note = talk_denied.then(|| unreadable("Some reviews and comments"));
        let talk = talk_section("Reviews and comments", talk, note);

        let mut chips: Vec<ItemChip> = why_chips(why)
            .into_iter()
            .filter(|c| checks_denied || c.tone != Tone::Bad)
            .collect();
        if failing {
            chips.push(chip("Checks failing", Tone::Bad));
        }
        if pull["merged"] == true {
            chips.push(chip("Merged", Tone::Good));
        } else if pull["state"] == "closed" {
            chips.push(chip("Closed", Tone::Neutral));
        } else if pull["draft"] == true {
            chips.push(chip("Draft", Tone::Neutral));
        }
        chips.extend(decision(&reviews));
        chips.extend(label_chips(pull));

        let user = pull["user"]["login"].as_str();
        let head = pull["head"]["ref"].as_str();
        let base = pull["base"]["ref"].as_str();
        let subtitle = match (user, head, base) {
            (Some(user), Some(head), Some(base)) => {
                Some(format!("{user} wants to merge {head} into {base}"))
            }
            _ => None,
        };
        let changes = pull["changed_files"].as_u64().map(|files| {
            let plural = if files == 1 { "file" } else { "files" };
            let count = |field: &str| pull[field].as_u64().unwrap_or(0);
            format!(
                "{files} {plural}, +{} -{}",
                count("additions"),
                count("deletions")
            )
        });

        Ok(ItemDetail {
            type_label: "Pull request".into(),
            subtitle,
            chips,
            facts: facts([
                ("Changes", changes.unwrap_or_default()),
                ("Milestone", text_of(&pull["milestone"]["title"])),
                ("Updated", day(&pull["updated_at"])),
            ]),
            sections: checks
                .into_iter()
                .chain(description(pull))
                .chain(talk)
                .collect(),
            fetched_at: Some(Utc::now()),
            ..Default::default()
        })
    }

    async fn issue_layout(
        &self,
        repo: &str,
        number: u64,
        issue: &Value,
    ) -> Result<ItemDetail, IntakeError> {
        let url = format!(
            "{}/repos/{repo}/issues/{number}/comments?per_page=100",
            self.api_base
        );
        let mut denied = false;
        let comments = allowed(self.get_all(url, None).await, &mut denied)?;
        let note = denied.then(|| unreadable("Comments"));
        let talk = talk_section("Comments", comments.iter().map(comment_of).collect(), note);
        let assignees: Vec<&str> = issue["assignees"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["login"].as_str())
            .collect();
        Ok(ItemDetail {
            type_label: "Issue".into(),
            chips: issue_chips(issue),
            facts: facts([
                ("Assignees", assignees.join(", ")),
                ("Milestone", text_of(&issue["milestone"]["title"])),
                ("Opened by", text_of(&issue["user"]["login"])),
            ]),
            sections: description(issue).into_iter().chain(talk).collect(),
            fetched_at: Some(Utc::now()),
            ..Default::default()
        })
    }
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(time.with_timezone(&Utc))
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

fn chip(text: &str, tone: Tone) -> ItemChip {
    ItemChip {
        text: text.to_string(),
        tone,
    }
}

fn facts<const N: usize>(all: [(&str, String); N]) -> Vec<ItemFact> {
    all.into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(label, text)| ItemFact {
            label: label.into(),
            text,
        })
        .collect()
}

/// Why a pull request is in the Inbox, from the status its poll gave it.
fn why_chips(why: &str) -> Vec<ItemChip> {
    why.split(", ")
        .filter_map(|part| match part {
            "review requested" => Some(chip("Review requested", Tone::Attention)),
            "checks failing" => Some(chip("Checks failing", Tone::Bad)),
            "1 review comments" => Some(chip("1 review comment", Tone::Neutral)),
            part if part.ends_with("review comments") => Some(chip(part, Tone::Neutral)),
            _ => None,
        })
        .collect()
}

fn label_chips(item: &Value) -> impl Iterator<Item = ItemChip> + '_ {
    let labels = item["labels"].as_array().into_iter().flatten();
    labels
        .filter_map(|l| l["name"].as_str())
        .map(|name| chip(name, Tone::Neutral))
}

fn issue_chips(issue: &Value) -> Vec<ItemChip> {
    let state = match issue["state"].as_str() {
        Some("open") => Some(chip("Open", Tone::Info)),
        Some("closed") => Some(chip("Closed", Tone::Good)),
        _ => None,
    };
    state.into_iter().chain(label_chips(issue)).collect()
}

/// Where the reviews stand: the last word of each reviewer.
fn decision(reviews: &[Value]) -> Option<ItemChip> {
    let mut last: HashMap<&str, &str> = HashMap::new();
    for review in reviews {
        let (Some(user), Some(state)) =
            (review["user"]["login"].as_str(), review["state"].as_str())
        else {
            continue;
        };
        if matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            last.insert(user, state);
        }
    }
    if last.values().any(|s| *s == "CHANGES_REQUESTED") {
        Some(chip("Changes requested", Tone::Bad))
    } else {
        last.values()
            .any(|s| *s == "APPROVED")
            .then(|| chip("Approved", Tone::Good))
    }
}

/// Whether a check run counts as failed, for the poll and for the read alike.
fn run_failed(run: &Value) -> bool {
    run["conclusion"]
        .as_str()
        .is_some_and(|c| !matches!(c, "success" | "neutral" | "skipped" | "stale"))
}

/// The failed checks, then the running ones; those that passed are only counted. Also says
/// whether one failed.
fn checks_section(runs: &[Value], statuses: &[Value], denied: bool) -> (Option<ItemSection>, bool) {
    enum State {
        Failed,
        Running,
        Passed,
    }
    let runs = runs.iter().map(|run| {
        let state = if run["status"] != "completed" {
            State::Running
        } else if run_failed(run) {
            State::Failed
        } else {
            State::Passed
        };
        let url = run["details_url"].as_str().or(run["html_url"].as_str());
        (state, text_of(&run["name"]), url)
    });
    let statuses = statuses.iter().map(|status| {
        let state = match status["state"].as_str() {
            Some("success") => State::Passed,
            Some("pending") => State::Running,
            _ => State::Failed,
        };
        (
            state,
            text_of(&status["context"]),
            status["target_url"].as_str(),
        )
    });
    let (mut failed, mut running, mut passed) = (Vec::new(), Vec::new(), 0);
    for (state, name, url) in runs.chain(statuses) {
        let row = |text: &str, tone| ItemLink {
            attachment_id: None,
            key: None,
            title: name.clone(),
            chip: Some(chip(text, tone)),
            url: url
                .filter(|u| u.starts_with("https://"))
                .map(str::to_string),
        };
        match state {
            State::Failed => failed.push(row("Failed", Tone::Bad)),
            State::Running => running.push(row("Running", Tone::Info)),
            State::Passed => passed += 1,
        }
    }
    let failing = !failed.is_empty();
    let total = failed.len() + running.len() + passed;
    let links: Vec<ItemLink> = failed.into_iter().chain(running).collect();
    let note = if denied {
        Some(unreadable("Checks"))
    } else {
        (links.is_empty()).then(|| "All checks passed".to_string())
    };
    let section = (total > 0 || denied).then(|| ItemSection {
        title: "Checks".into(),
        count: (total > 0).then(|| format!("{passed}/{total} passed")),
        links,
        note,
        ..Default::default()
    });
    (section, failing)
}

fn description(item: &Value) -> Option<ItemSection> {
    let markdown = markdown::from_html(item["body"].as_str().unwrap_or(""));
    (!markdown.is_empty()).then(|| ItemSection {
        title: "Description".into(),
        markdown: Some(markdown),
        ..Default::default()
    })
}

fn comment_of(comment: &Value) -> ItemComment {
    ItemComment {
        author: comment["user"]["login"]
            .as_str()
            .unwrap_or("Unknown")
            .to_string(),
        at: time(&comment["created_at"]),
        markdown: markdown::from_html(comment["body"].as_str().unwrap_or("")),
        ..Default::default()
    }
}

/// The newest comments by time, oldest first.
fn talk_section(
    title: &str,
    mut comments: Vec<ItemComment>,
    mut note: Option<String>,
) -> Option<ItemSection> {
    comments.sort_by_key(|c| c.at);
    let total = comments.len();
    let older = total.saturating_sub(COMMENTS);
    comments.drain(..older);
    if older > 0 {
        let plural = if older == 1 {
            "comment is"
        } else {
            "comments are"
        };
        note.get_or_insert(format!("{older} older {plural} on GitHub"));
    }
    (total > 0 || note.is_some()).then(|| ItemSection {
        title: title.into(),
        count: (total > 0).then(|| total.to_string()),
        comments,
        note,
        ..Default::default()
    })
}

/// `.../pull/12`; a repository may be named `pull` too.
fn is_pull_url(url: &str) -> bool {
    url.rsplit('/').nth(1) == Some("pull")
}

fn reference(item: &SourceItem) -> Result<(String, u64), IntakeError> {
    ensure_kind(item, SourceKind::Github)?;
    parse_external_id(&item.external_id).ok_or_else(|| {
        IntakeError::Invalid(format!("not a GitHub reference: {}", item.external_id))
    })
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
    let of_pull =
        issue.get("pull_request").is_some() || issue["html_url"].as_str().is_some_and(is_pull_url);
    let detail = ItemDetail {
        type_label: if of_pull { "Pull request" } else { "Issue" }.into(),
        chips: if of_pull {
            let draft = (issue["draft"] == true).then(|| chip("Draft", Tone::Neutral));
            why_chips(status)
                .into_iter()
                .chain(draft)
                .chain(label_chips(issue))
                .collect()
        } else {
            issue_chips(issue)
        },
        ..Default::default()
    };
    SourceItem {
        id: format!("github:{external_id}"),
        source: SourceKind::Github,
        url: issue["html_url"].as_str().unwrap_or("").to_string(),
        title: issue["title"].as_str().unwrap_or("").to_string(),
        body: markdown::from_html(issue["body"].as_str().unwrap_or("")),
        status: status.to_string(),
        external_id,
        seen: false,
        dismissed: false,
        changes: Vec::new(),
        session_id: None,
        detail: Some(detail),
        updated_at: time(&issue["updated_at"]).unwrap_or_else(Utc::now),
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

    /// GitHub that takes 300 ms for each answer; every own pull request has failing checks.
    struct SlowGithub {
        pulls: u64,
        /// Requests under way: now, and the most at one time.
        busy: std::sync::Mutex<(usize, usize)>,
    }

    #[async_trait]
    impl HttpClient for SlowGithub {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
            {
                let mut busy = self.busy.lock().unwrap();
                busy.0 += 1;
                busy.1 = busy.1.max(busy.0);
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            self.busy.lock().unwrap().0 -= 1;
            let url = request.url.as_str();
            let body = if url.contains("author%3A%40me") {
                let mine = (1..=self.pulls).map(|n| issue("o/r", n, "mine", json!({})));
                json!({"items": mine.collect::<Vec<_>>()})
            } else if url.contains("/pulls/") {
                json!({"review_comments": 0, "head": {"sha": "abc123"}})
            } else if url.ends_with("/status") {
                json!({"state": "failure"})
            } else if url.contains("/issues?filter") {
                json!([])
            } else {
                json!({"items": [], "check_runs": []})
            };
            Ok(HttpResponse::json(200, &body))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn many_own_pull_requests_are_read_well_within_the_time_an_app_waits() {
        let github = Arc::new(SlowGithub {
            pulls: 40,
            busy: Default::default(),
        });
        let started = tokio::time::Instant::now();
        let slow = GithubSource::new(github.clone(), Token::new("ghp_secret"));
        let items = slow.poll().await.unwrap();
        let ids: Vec<_> = items.iter().map(|i| i.external_id.clone()).collect();
        let in_order: Vec<_> = (1..=40).map(|n| format!("o/r#{n}")).collect();
        assert_eq!(ids, in_order);
        // The apps give up after 30 seconds.
        let took = started.elapsed();
        assert!(took.as_secs() < 10, "{took:?}");
        let most = github.busy.lock().unwrap().1;
        assert!(most <= 8, "{most} requests at one time");
    }

    fn pull(body: &str) -> Value {
        json!({"number": 10, "title": "Retry uploads", "body": body, "state": "open",
            "html_url": "https://github.com/o/r/pull/10", "updated_at": "2024-05-03T10:00:00Z",
            "user": {"login": "dana"}, "head": {"ref": "fix/retry", "sha": "abc123"},
            "base": {"ref": "main"}, "changed_files": 6, "additions": 120, "deletions": 34,
            "draft": true, "milestone": {"title": "1.4"}, "labels": [{"name": "upload"}]})
    }

    fn run(name: &str, status: &str, conclusion: Option<&str>) -> Value {
        json!({"name": name, "status": status, "conclusion": conclusion,
            "details_url": format!("https://ci.example.test/{name}")})
    }

    fn user(login: &str) -> Value {
        json!({"login": login})
    }

    fn full_pull(req: &HttpRequest) -> HttpResponse {
        let url = req.url.as_str();
        let ok = |body: Value| HttpResponse::json(200, &body);
        if url.ends_with("/pulls/10") {
            ok(pull("Fixes <b>it</b>"))
        } else if url.contains("/check-runs") {
            ok(json!({"check_runs": [
                run("lint", "completed", Some("success")),
                run("e2e", "in_progress", None),
                run("unit", "completed", Some("failure")),
                run("docs", "completed", Some("skipped")),
            ]}))
        } else if url.contains("/commits/abc123/status") {
            ok(json!({"statuses": [{"context": "deploy", "state": "success"}]}))
        } else if url.contains("/pulls/10/reviews") {
            ok(json!([
                {"user": user("noam"), "state": "CHANGES_REQUESTED", "body": "See below",
                 "submitted_at": "2024-05-01T10:00:00Z"},
                {"user": user("noam"), "state": "COMMENTED", "body": "",
                 "submitted_at": "2024-05-01T10:00:00Z"},
                {"user": user("me"), "state": "PENDING", "body": "draft of mine"},
            ]))
        } else if url.contains("/pulls/10/comments") {
            ok(
                json!([{"user": user("noam"), "body": "Why three?", "path": "src/upload.rs",
                "line": null, "original_line": 40, "created_at": "2024-05-01T11:00:00Z"}]),
            )
        } else if url.contains("/issues/10/comments") {
            ok(
                json!([{"user": user("dana"), "body": "Ready", "created_at": "2024-05-01T09:00:00Z"}]),
            )
        } else {
            HttpResponse::json(404, &json!({}))
        }
    }

    async fn read(
        status: &str,
        handler: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> Result<SourceItem, IntakeError> {
        let src = source(Arc::new(FakeHttp::new(handler)));
        let item = item_from_issue(&issue("o/r", 10, "old", json!({})), "o/r", 10, status);
        src.detail(&item).await
    }

    fn chips(detail: &ItemDetail) -> Vec<(&str, Tone)> {
        detail
            .chips
            .iter()
            .map(|c| (c.text.as_str(), c.tone))
            .collect()
    }

    fn facts(detail: &ItemDetail) -> Vec<(&str, &str)> {
        detail
            .facts
            .iter()
            .map(|f| (f.label.as_str(), f.text.as_str()))
            .collect()
    }

    #[tokio::test]
    async fn a_pull_request_is_laid_out_with_checks_reviews_and_comments() {
        let item = read("review requested, 1 review comments", full_pull)
            .await
            .unwrap();
        assert_eq!(item.title, "Retry uploads");
        assert_eq!(item.body, "Fixes **it**");
        assert_eq!(item.status, "review requested, 1 review comments");
        let detail = item.detail.unwrap();
        assert_eq!(detail.type_label, "Pull request");
        assert_eq!(
            detail.subtitle.as_deref(),
            Some("dana wants to merge fix/retry into main")
        );
        assert_eq!(
            chips(&detail),
            [
                ("Review requested", Tone::Attention),
                ("1 review comment", Tone::Neutral),
                ("Checks failing", Tone::Bad),
                ("Draft", Tone::Neutral),
                ("Changes requested", Tone::Bad),
                ("upload", Tone::Neutral),
            ]
        );
        assert_eq!(
            facts(&detail),
            [
                ("Changes", "6 files, +120 -34"),
                ("Milestone", "1.4"),
                ("Updated", "3 May 2024")
            ]
        );
        let titles: Vec<_> = detail
            .sections
            .iter()
            .map(|s| (s.title.as_str(), s.count.as_deref()))
            .collect();
        assert_eq!(
            titles,
            [
                ("Checks", Some("3/5 passed")),
                ("Description", None),
                ("Reviews and comments", Some("3"))
            ]
        );
        let checks: Vec<_> = detail.sections[0]
            .links
            .iter()
            .map(|l| (l.title.as_str(), l.chip.as_ref().unwrap().text.as_str()))
            .collect();
        assert_eq!(checks, [("unit", "Failed"), ("e2e", "Running")]);
        let talk: Vec<_> = detail.sections[2]
            .comments
            .iter()
            .map(|c| {
                (
                    c.author.as_str(),
                    c.markdown.as_str(),
                    c.place.as_deref(),
                    c.chip.as_ref().map(|c| c.text.as_str()),
                )
            })
            .collect();
        assert_eq!(
            talk,
            [
                ("dana", "Ready", None, None),
                ("noam", "See below", None, Some("Changes requested")),
                ("noam", "Why three?", Some("src/upload.rs, line 40"), None),
            ]
        );
    }

    #[tokio::test]
    async fn a_part_the_token_may_not_read_is_a_note_and_the_rest_is_shown() {
        let item = read("assigned", |req| {
            if req.url.contains("/check-runs") || req.url.contains("/status") {
                HttpResponse::json(403, &json!({"message": "Resource not accessible"}))
            } else if req.url.ends_with("/pulls/10") {
                HttpResponse::json(200, &pull("text"))
            } else {
                HttpResponse::json(200, &json!([]))
            }
        })
        .await
        .unwrap();
        let sections = item.detail.unwrap().sections;
        assert_eq!(sections.len(), 2, "{sections:?}");
        assert_eq!(sections[0].title, "Checks");
        assert_eq!(sections[0].count, None);
        assert_eq!(
            sections[0].note.as_deref(),
            Some("Checks could not be read: this token has no permission for them")
        );
        assert_eq!(sections[1].title, "Description");
    }

    #[tokio::test]
    async fn an_almost_empty_pull_request_has_no_empty_parts() {
        let item = read("review requested", |req| {
            let url = req.url.as_str();
            if url.ends_with("/pulls/10") {
                HttpResponse::json(
                    200,
                    &json!({"title": "t", "body": null, "state": "open",
                    "head": {"sha": "abc123"}}),
                )
            } else if url.contains("/check-runs") {
                HttpResponse::json(200, &json!({"check_runs": []}))
            } else if url.contains("/status") {
                HttpResponse::json(200, &json!({"statuses": []}))
            } else {
                HttpResponse::json(200, &json!([]))
            }
        })
        .await
        .unwrap();
        let detail = item.detail.unwrap();
        assert!(detail.sections.is_empty(), "{:?}", detail.sections);
        assert_eq!(detail.subtitle, None);
        assert_eq!(chips(&detail), [("Review requested", Tone::Attention)]);
    }

    #[tokio::test]
    async fn a_pull_request_that_cannot_be_read_at_all_is_an_error() {
        let answer = read("assigned", |_| HttpResponse::json(502, &json!({}))).await;
        assert!(answer.is_err());
    }

    #[tokio::test]
    async fn an_issue_is_laid_out_with_its_comments() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.contains("/issues/20/comments") {
                let comments: Vec<Value> = (1..=32)
                    .map(|n| {
                        json!({"user": user("ann"), "body": format!("c{n}"),
                        "created_at": format!("2024-05-01T10:{n:02}:00Z")})
                    })
                    .collect();
                HttpResponse::json(200, &json!(comments))
            } else {
                HttpResponse::json(
                    200,
                    &json!({"title": "Crash", "body": "Steps", "state": "open",
                    "user": user("ann"), "assignees": [user("me"), user("bo")],
                    "milestone": {"title": "2.0"}, "labels": [{"name": "bug"}],
                    "updated_at": "2024-05-03T10:00:00Z"}),
                )
            }
        }));
        let src = source(fake);
        let mut listed = issue("o/r", 20, "Crash", json!({}));
        listed["html_url"] = json!("https://github.com/o/r/issues/20");
        let item = item_from_issue(&listed, "o/r", 20, "assigned");
        let detail = src.detail(&item).await.unwrap().detail.unwrap();
        assert_eq!(detail.type_label, "Issue");
        assert_eq!(
            chips(&detail),
            [("Open", Tone::Info), ("bug", Tone::Neutral)]
        );
        assert_eq!(
            facts(&detail),
            [
                ("Assignees", "me, bo"),
                ("Milestone", "2.0"),
                ("Opened by", "ann")
            ]
        );
        assert_eq!(detail.sections[0].title, "Description");
        let comments = &detail.sections[1];
        assert_eq!(comments.title, "Comments");
        assert_eq!(comments.count.as_deref(), Some("32"));
        assert_eq!(comments.comments.len(), 30);
        assert_eq!(comments.comments[0].markdown, "c3");
        assert_eq!(
            comments.note.as_deref(),
            Some("2 older comments are on GitHub")
        );
    }

    #[tokio::test]
    async fn a_poll_already_says_type_and_why_and_converts_the_text() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.contains("review-requested") {
                HttpResponse::json(
                    200,
                    &json!({"items": [issue("o/r", 1, "t",
                    json!({"body": "<i>x</i>", "draft": true}))]}),
                )
            } else if req.url.contains("/search/") {
                HttpResponse::json(200, &json!({"items": []}))
            } else {
                HttpResponse::json(200, &json!([]))
            }
        }));
        let item = source(fake).poll().await.unwrap().remove(0);
        assert_eq!(item.body, "_x_");
        let detail = item.detail.unwrap();
        assert_eq!(detail.type_label, "Pull request");
        assert_eq!(
            chips(&detail),
            [
                ("Review requested", Tone::Attention),
                ("Draft", Tone::Neutral)
            ]
        );
    }

    #[tokio::test]
    async fn a_part_of_an_own_pull_request_that_fails_does_not_fail_the_poll() {
        for status in [403, 404, 500] {
            let fake = Arc::new(FakeHttp::new(move |req| {
                let url = req.url.as_str();
                // #10: check runs and commit status refused; #11: the pull request itself;
                // #12: check runs only, so the commit status still says it fails.
                if url.contains("/abc123/")
                    || url.ends_with("/pulls/11")
                    || url.contains("/feed01/check-runs")
                {
                    HttpResponse::json(status, &json!({}))
                } else {
                    router(req)
                }
            }));
            let items = source(fake).poll().await.unwrap();
            let found: Vec<_> = items
                .iter()
                .map(|i| (i.external_id.as_str(), i.status.as_str()))
                .collect();
            assert_eq!(
                found,
                [
                    ("o/r#1", "review requested"),
                    ("o/r#2", "review requested"),
                    ("o/r#10", "2 review comments"),
                    ("o/r#12", "checks failing"),
                    ("o/r#20", "assigned"),
                ],
                "HTTP {status}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_login_on_a_part_still_fails_the_poll() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.contains("/check-runs") {
                HttpResponse::json(401, &json!({}))
            } else {
                router(req)
            }
        }));
        let error = source(fake).poll().await.unwrap_err();
        assert!(
            matches!(error, IntakeError::Status { status: 401, .. }),
            "{error}"
        );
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

    #[test]
    fn a_repository_named_pull_does_not_make_its_issues_pull_requests() {
        let mut listed = issue("o/pull", 3, "t", json!({}));
        listed["html_url"] = json!("https://github.com/o/pull/issues/3");
        let item = item_from_issue(&listed, "o/pull", 3, "assigned");
        assert_eq!(item.detail.unwrap().type_label, "Issue");
    }

    #[tokio::test]
    async fn poll_and_read_agree_on_which_checks_fail() {
        for (conclusion, failing) in [
            ("cancelled", true),
            ("action_required", true),
            ("startup_failure", true),
            ("timed_out", true),
            ("neutral", false),
            ("stale", false),
        ] {
            let handler = move |req: &HttpRequest| {
                if req.url.contains("/commits/abc123/check-runs") {
                    HttpResponse::json(
                        200,
                        &json!({"check_runs": [run("x", "completed", Some(conclusion))]}),
                    )
                } else if req.url.ends_with("/pulls/10") {
                    HttpResponse::json(200, &json!({"head": {"sha": "abc123"}}))
                } else {
                    router(req)
                }
            };
            let items = source(Arc::new(FakeHttp::new(handler)))
                .poll()
                .await
                .unwrap();
            let listed = items
                .iter()
                .any(|i| i.external_id == "o/r#10" && i.status == "checks failing");
            assert_eq!(listed, failing, "poll: {conclusion}");
            let detail = read("assigned", handler).await.unwrap().detail.unwrap();
            let chip = ("Checks failing", Tone::Bad);
            assert_eq!(
                chips(&detail).contains(&chip),
                failing,
                "read: {conclusion}"
            );
        }
    }

    /// Pull request 10 (`/pulls/10`) and issue 20, with "me" as the login of the token.
    fn actionable(
        author: &'static str,
        pull: Value,
        issue: Value,
        push: bool,
    ) -> impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static {
        move |req| {
            let url = req.url.as_str();
            let ok = |body: Value| HttpResponse::json(200, &body);
            let merged = |base: Value, more: &Value| {
                let mut base = base;
                for (k, v) in more.as_object().into_iter().flatten() {
                    base[k] = v.clone();
                }
                base
            };
            if req.method != Method::Get {
                if url.ends_with("/graphql") {
                    ok(json!({"data": {}}))
                } else if url.ends_with("/assignees") {
                    ok(json!({"assignees": if push { vec![user("me")] } else { Vec::new() }}))
                } else {
                    ok(json!({}))
                }
            } else if url.ends_with("/user") {
                ok(user("me"))
            } else if url.ends_with("/repos/o/r") {
                ok(json!({"permissions": {"push": push, "triage": push}}))
            } else if url.ends_with("/pulls/10") {
                let base = json!({"state": "open", "node_id": "PR_1", "user": user(author),
                    "head": {"sha": "abc123"}});
                ok(merged(base, &pull))
            } else if url.ends_with("/issues/20") {
                let base = json!({"state": "open", "user": user("dana"), "assignees": []});
                ok(merged(base, &issue))
            } else {
                ok(json!([]))
            }
        }
    }

    async fn offered(
        of_pull: bool,
        handler: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> Vec<(String, bool)> {
        let src = source(Arc::new(FakeHttp::new(handler)));
        let detail = src.detail(&target(of_pull)).await.unwrap().detail.unwrap();
        let actions = detail.actions.into_iter();
        actions.map(|a| (a.id, a.blocked.is_some())).collect()
    }

    fn target(of_pull: bool) -> SourceItem {
        let (number, extra) = match of_pull {
            true => (10, json!({"pull_request": {}})),
            false => (20, json!({"html_url": "https://github.com/o/r/issues/20"})),
        };
        let mut item =
            item_from_issue(&issue("o/r", number, "t", extra), "o/r", number, "assigned");
        // As the owner saw it.
        if let Some(detail) = &mut item.detail {
            detail.revision = of_pull.then(|| "abc123".into());
        }
        item
    }

    fn open_to(ids: &[&str]) -> Vec<(String, bool)> {
        ids.iter().map(|id| (id.to_string(), false)).collect()
    }

    #[tokio::test]
    async fn what_can_be_done_depends_on_whose_it_is_and_where_it_stands() {
        let none = || json!({});
        let theirs = offered(true, actionable("dana", none(), none(), true)).await;
        assert_eq!(theirs, open_to(&["approve", "request_changes", "comment"]));
        let mine = offered(true, actionable("me", none(), none(), true)).await;
        assert_eq!(mine, open_to(&["comment"]));
        let draft = actionable("me", json!({"draft": true}), none(), true);
        assert_eq!(offered(true, draft).await, open_to(&["ready", "comment"]));
        let closed = actionable("dana", json!({"state": "closed"}), none(), true);
        assert_eq!(offered(true, closed).await, open_to(&["comment"]));

        let open = offered(false, actionable("x", none(), none(), true)).await;
        assert_eq!(open, open_to(&["close", "assign_me", "comment"]));
        let done = json!({"state": "closed", "assignees": [user("me")]});
        let done = offered(false, actionable("x", none(), done, true)).await;
        assert_eq!(done, open_to(&["reopen", "comment"]));
        let reader = offered(false, actionable("x", none(), none(), false)).await;
        assert_eq!(
            reader,
            [
                ("close".to_string(), true),
                ("assign_me".to_string(), true),
                ("comment".to_string(), false)
            ]
        );
    }

    async fn acted(
        of_pull: bool,
        action: &str,
        value: &str,
        handler: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> (Result<(), IntakeError>, Vec<(Method, String, Value)>) {
        let fake = Arc::new(FakeHttp::new(handler));
        let answer = source(fake.clone())
            .act(&target(of_pull), action, value)
            .await;
        let writes = fake
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| {
                let path = r.url.strip_prefix(API).unwrap().to_string();
                (r.method, path, r.body_json().unwrap())
            })
            .collect();
        (answer, writes)
    }

    #[tokio::test]
    async fn each_action_writes_once_what_it_says() {
        let none = || json!({});
        let theirs = || actionable("dana", json!({"draft": false}), json!({}), true);
        for (action, value, event) in [
            ("approve", "", "APPROVE"),
            ("request_changes", "Why?", "REQUEST_CHANGES"),
        ] {
            let (answer, writes) = acted(true, action, value, theirs()).await;
            answer.unwrap();
            let body = match value {
                "" => json!({"event": event, "commit_id": "abc123"}),
                value => json!({"event": event, "commit_id": "abc123", "body": value}),
            };
            assert_eq!(
                writes,
                [(Method::Post, "/repos/o/r/pulls/10/reviews".into(), body)]
            );
        }

        let draft = actionable("me", json!({"draft": true}), none(), true);
        let (answer, writes) = acted(true, "ready", "", draft).await;
        answer.unwrap();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1, "/graphql");
        assert_eq!(writes[0].2["variables"], json!({"id": "PR_1"}));
        let query = writes[0].2["query"].as_str().unwrap();
        assert!(query.contains("markPullRequestReadyForReview"), "{query}");

        let issue_in = |state: &str| actionable("x", none(), json!({"state": state}), true);
        for (action, before, after) in [("close", "open", "closed"), ("reopen", "closed", "open")] {
            let (answer, writes) = acted(false, action, "", issue_in(before)).await;
            answer.unwrap();
            assert_eq!(
                writes,
                [(
                    Method::Patch,
                    "/repos/o/r/issues/20".into(),
                    json!({"state": after})
                )]
            );
        }
        let (answer, writes) = acted(false, "assign_me", "", issue_in("open")).await;
        answer.unwrap();
        assert_eq!(writes[0].2, json!({"assignees": ["me"]}));
    }

    #[tokio::test]
    async fn what_cannot_or_need_no_longer_be_done_is_said_and_not_sent() {
        let none = || json!({});
        for (of_pull, action, value, handler, words) in [
            (
                true,
                "approve",
                "",
                actionable("me", none(), none(), true),
                "your own pull request",
            ),
            (
                true,
                "approve",
                "",
                actionable(
                    "dana",
                    json!({"state": "closed", "merged": true}),
                    none(),
                    true,
                ),
                "merged",
            ),
            (
                true,
                "request_changes",
                "",
                actionable("dana", none(), none(), true),
                "needs a value",
            ),
            (
                false,
                "close",
                "",
                actionable("x", none(), json!({"state": "closed"}), true),
                "already closed",
            ),
        ] {
            let (answer, writes) = acted(of_pull, action, value, handler).await;
            let error = answer.unwrap_err().to_string();
            assert!(error.contains(words), "{action}: {error}");
            assert!(writes.is_empty(), "{action}: {writes:?}");
        }
        // GitHub drops an assignee it may not add without saying so.
        let (answer, _) = acted(
            false,
            "assign_me",
            "",
            actionable("x", none(), none(), false),
        )
        .await;
        assert!(answer.is_err());
    }

    #[tokio::test]
    async fn a_refusal_of_the_graphql_endpoint_is_told_in_its_words() {
        let handler = |req: &HttpRequest| match req.url.ends_with("/graphql") {
            true => HttpResponse::json(200, &json!({"errors": [{"message": "Not permitted"}]})),
            false => actionable("me", json!({"draft": true}), json!({}), true)(req),
        };
        let (answer, _) = acted(true, "ready", "", handler).await;
        assert_eq!(answer.unwrap_err().to_string(), "Not permitted");
    }

    #[tokio::test]
    async fn a_review_is_of_the_commit_the_owner_saw() {
        let fake = Arc::new(FakeHttp::new(full_pull));
        let item = item_from_issue(&issue("o/r", 10, "old", json!({})), "o/r", 10, "assigned");
        let read = source(fake).detail(&item).await.unwrap();
        assert_eq!(read.detail.unwrap().revision.as_deref(), Some("abc123"));

        let moved = actionable("dana", json!({"head": {"sha": "new456"}}), json!({}), true);
        let (answer, writes) = acted(true, "approve", "", moved).await;
        let error = answer.unwrap_err().to_string();
        assert_eq!(
            error,
            "New commits were pushed since you opened this. Look at them first."
        );
        assert!(writes.is_empty());
    }

    #[tokio::test]
    async fn a_commit_that_is_approved_already_is_not_approved_again() {
        let theirs = actionable("dana", json!({}), json!({}), true);
        let approved = move |req: &HttpRequest| match req.url.contains("/pulls/10/reviews?") {
            true => HttpResponse::json(
                200,
                &json!([{"user": user("me"), "state": "APPROVED", "commit_id": "abc123"}]),
            ),
            false => theirs(req),
        };
        let (answer, writes) = acted(true, "approve", "", approved).await;
        let error = answer.unwrap_err().to_string();
        assert!(error.contains("approved this commit already"), "{error}");
        assert!(writes.is_empty());
    }

    #[tokio::test]
    async fn a_refused_write_is_explained_and_an_unread_item_is_not_written() {
        for status in [403, 404] {
            let theirs = actionable("dana", json!({}), json!({}), true);
            let refused = move |req: &HttpRequest| match req.method {
                Method::Get => theirs(req),
                _ => HttpResponse::json(
                    status,
                    &json!({"message": "Resource not accessible by personal access token"}),
                ),
            };
            let (answer, _) = acted(true, "approve", "", refused).await;
            assert_eq!(
                answer.unwrap_err().to_string(),
                "Your GitHub token may not do this. It needs write access to pull requests of o/r."
            );
        }
        let down = |_: &HttpRequest| HttpResponse::json(502, &json!({}));
        let (answer, writes) = acted(false, "close", "", down).await;
        assert!(matches!(answer, Err(IntakeError::NotSent(_))), "{answer:?}");
        assert!(writes.is_empty());
    }

    #[tokio::test]
    async fn an_archived_repository_says_that_nothing_can_be_changed() {
        let theirs = actionable("dana", json!({}), json!({}), true);
        let archived = move |req: &HttpRequest| match req.url.ends_with("/repos/o/r") {
            true => HttpResponse::json(200, &json!({"archived": true})),
            false => theirs(req),
        };
        let src = source(Arc::new(FakeHttp::new(archived)));
        let detail = src.detail(&target(true)).await.unwrap().detail.unwrap();
        assert!(!detail.actions.is_empty());
        for action in detail.actions {
            let words = action.blocked.expect(&action.id);
            assert!(words.contains("archived"), "{words}");
        }
    }
}
