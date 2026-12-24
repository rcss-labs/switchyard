//! One pull request: found by its branch, read with ETags, its failed log, and the two writes.
//!
//! REST answers are asked for again with `If-None-Match`, which GitHub does not count. Only the
//! resolved state of review conversations needs GraphQL, which has no ETags: it is asked for when
//! the pull request or its review comments changed, or when the caller wants everything again.

use crate::error::IntakeError;
use crate::http::{refusal, send_checked, wait_of, HttpClient, HttpRequest, RetryPolicy};
use crate::source::Token;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::{
    CheckState, MergeMethod, MergeState, PullCheck, PullRequest, PullState, ReviewComment,
    ReviewThread,
};

const SERVICE: &str = "github";
const API: &str = "https://api.github.com";
/// Of a job's log, what is kept: the error of a failed step is near its end.
const LOG_BYTES: usize = 8 * 1024 * 1024;
const LOG_LINES: usize = 200;
const LINE_CHARS: usize = 400;
const LOG_TEXT_BYTES: usize = 32 * 1024;
const CHECK_TEXT_CHARS: usize = 4000;
/// Pages of 100: of checks, of commit statuses and of review conversations.
const PAGES: usize = 10;

const READ: &str = "query($owner:String!,$name:String!,$number:Int!){viewer{login} \
repository(owner:$owner,name:$name){mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed \
viewerDefaultMergeMethod pullRequest(number:$number){reviewDecision \
reviews(last:30){nodes{id state author{login}}} \
reviewThreads(first:100){pageInfo{hasNextPage endCursor} \
nodes{id isResolved isOutdated path line originalLine \
comments(first:30){pageInfo{hasNextPage} nodes{author{login} body createdAt url}}}}}}}";
const MORE_THREADS: &str = "query($owner:String!,$name:String!,$number:Int!,$after:String){\
repository(owner:$owner,name:$name){pullRequest(number:$number){\
reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor} \
nodes{id isResolved isOutdated path line originalLine \
comments(first:30){pageInfo{hasNextPage} nodes{author{login} body createdAt url}}}}}}}";
const READY: &str = "mutation($id:ID!){markPullRequestReadyForReview(\
input:{pullRequestId:$id}){clientMutationId}}";
const MERGE: &str = "mutation($id:ID!,$sha:GitObjectID!,$method:PullRequestMergeMethod!){\
mergePullRequest(input:{pullRequestId:$id,expectedHeadOid:$sha,mergeMethod:$method})\
{clientMutationId}}";

/// A pull request on github.com.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRef {
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
}

impl PullRef {
    /// Of an address like `https://github.com/acme/tool/pull/7`, and no other.
    pub fn from_url(url: &str) -> Option<PullRef> {
        let rest = url.trim().strip_prefix("https://github.com/")?;
        let rest = rest.split(['?', '#']).next()?;
        let mut parts = rest.split('/');
        let (owner, name, pull) = (parts.next()?, parts.next()?, parts.next()?);
        let number = parts.next()?.parse().ok()?;
        let repo = format!("{owner}/{name}");
        (pull == "pull" && number > 0 && is_repo(&repo)).then_some(PullRef { repo, number })
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}/pull/{}", self.repo, self.number)
    }
}

/// `owner/name` with nothing that would change the address it is put into.
fn is_repo(repo: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && !matches!(s, "." | "..")
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// Whether the head of `pull` is `branch` of `owner`.
fn is_head_of(pull: &Value, owner: &str, branch: &str) -> bool {
    let head = &pull["head"];
    let of = head["repo"]["full_name"]
        .as_str()
        .and_then(|name| name.split('/').next())
        .or_else(|| head["user"]["login"].as_str());
    head["ref"] == branch && of.is_some_and(|of| of.eq_ignore_ascii_case(owner))
}

/// What was answered before, by address, and the last answer of GraphQL.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    answers: HashMap<String, (String, Value)>,
    graph: Option<Value>,
    /// What was missing of that answer.
    graph_notes: Vec<String>,
}

/// A pull request as read, with what the caller needs beside what is shown.
#[derive(Debug, Clone)]
pub struct PullRead {
    pub pull: PullRequest,
    /// Names it in the writes.
    pub node_id: String,
    /// One entry for every review of others and every open conversation: a new one is news.
    pub review_marks: Vec<String>,
    /// The commit that the merge made; only of a merged one.
    pub merge_commit: Option<String>,
    /// When it was opened.
    pub opened_at: Option<DateTime<Utc>>,
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    /// Its title; may be empty.
    pub name: String,
    pub url: String,
}

/// The part of a job's log around its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLog {
    pub step: Option<String>,
    pub text: String,
    pub truncated: bool,
}

pub struct GithubPulls {
    client: Arc<dyn HttpClient>,
    token: Token,
    retry: RetryPolicy,
}

impl GithubPulls {
    pub fn new(client: Arc<dyn HttpClient>, token: Token) -> Self {
        Self {
            client,
            token,
            // Nothing here waits: a limit is told to the caller, which leaves GitHub alone.
            retry: RetryPolicy {
                max_retries: 0,
                ..RetryPolicy::default()
            },
        }
    }

    fn authed(&self, request: HttpRequest) -> HttpRequest {
        request
            .header("Authorization", format!("Bearer {}", self.token.expose()))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    /// `path` starts with `/`, so the token goes to the API and nowhere else.
    async fn get(&self, path: &str) -> Result<Value, IntakeError> {
        let request = self.authed(HttpRequest::get(format!("{API}{path}")));
        send_checked(self.client.as_ref(), SERVICE, request, &self.retry)
            .await?
            .parse_json(SERVICE)
    }

    /// A read that costs nothing when nothing changed. Also says whether it did.
    async fn get_seen(&self, path: &str, seen: &mut Seen) -> Result<(Value, bool), IntakeError> {
        let mut request = self.authed(HttpRequest::get(format!("{API}{path}")));
        if let Some((etag, _)) = seen.answers.get(path) {
            request = request.header("If-None-Match", etag.clone());
        }
        let response = send_checked(self.client.as_ref(), SERVICE, request, &self.retry).await?;
        if response.status == 304 {
            if let Some((_, value)) = seen.answers.get(path) {
                return Ok((value.clone(), false));
            }
        }
        let value = response.parse_json(SERVICE)?;
        if let Some(etag) = response.header("etag") {
            seen.answers
                .insert(path.to_string(), (etag.to_string(), value.clone()));
        }
        Ok((value, true))
    }

    /// The data of an answer and, beside it, what GitHub says went wrong.
    async fn ask(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<(Value, Option<String>), IntakeError> {
        let body = json!({"query": query, "variables": variables});
        let request = self.authed(HttpRequest::post_json(format!("{API}/graphql"), &body));
        // Sent once: a write whose answer is lost may still have happened.
        let response = send_checked(self.client.as_ref(), SERVICE, request, &self.retry).await?;
        let answer = response.parse_json(SERVICE)?;
        let error = answer["errors"].get(0).map(|error| {
            if error["type"] == "RATE_LIMITED" {
                return Err(IntakeError::RateLimited {
                    service: SERVICE,
                    retry_after: wait_of(&response, Duration::from_secs(60)),
                });
            }
            let reason = error["message"].as_str().unwrap_or("GitHub refused it");
            Ok(one_line(reason, 300))
        });
        Ok((answer["data"].clone(), error.transpose()?))
    }

    async fn write(&self, query: &str, variables: Value) -> Result<(), IntakeError> {
        match self.ask(query, variables).await? {
            (_, None) => Ok(()),
            (_, Some(reason)) => Err(IntakeError::Refused {
                service: SERVICE,
                status: 200,
                reason,
            }),
        }
    }

    /// The review conversations and what the repository allows. What could be read is used,
    /// and the rest is said in `seen.graph_notes`.
    async fn read_graph(&self, pr: &PullRef, seen: &mut Seen) -> Result<(), IntakeError> {
        let (owner, name) = pr.repo.split_once('/').unwrap_or_default();
        let mut variables = json!({"owner": owner, "name": name, "number": pr.number});
        let (mut data, error) = self.ask(READ, variables.clone()).await?;
        if !data["repository"]["pullRequest"].is_object() {
            return Err(IntakeError::Refused {
                service: SERVICE,
                status: 200,
                reason: error.unwrap_or_else(|| "it gave no pull request".into()),
            });
        }
        let mut notes: Vec<String> = error
            .into_iter()
            .map(|error| format!("GitHub could not give all of the review comments: {error}"))
            .collect();
        let threads = &mut data["repository"]["pullRequest"]["reviewThreads"];
        let mut page = threads["pageInfo"].take();
        for _ in 1..PAGES {
            if page["hasNextPage"] != true {
                break;
            }
            variables["after"] = page["endCursor"].clone();
            let (mut more, error) = self.ask(MORE_THREADS, variables.clone()).await?;
            let next = &mut more["repository"]["pullRequest"]["reviewThreads"];
            match (next["nodes"].take(), threads["nodes"].as_array_mut()) {
                (Value::Array(nodes), Some(all)) => all.extend(nodes),
                _ => {
                    let error = error.unwrap_or_else(|| "no answer".into());
                    notes.push(format!("Some review comments could not be read: {error}"));
                    break;
                }
            }
            page = next["pageInfo"].take();
        }
        if page["hasNextPage"] == true {
            notes.push("There are more review conversations than are shown.".into());
        }
        let long = threads["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| t["comments"]["pageInfo"]["hasNextPage"] == true);
        if long {
            notes.push("Long review conversations are shown in part.".into());
        }
        seen.graph = Some(data);
        seen.graph_notes = notes;
        Ok(())
    }

    /// All pages of a list whose answer has `total_count` and the items under `key`.
    async fn get_pages(
        &self,
        path: &str,
        key: &str,
        what: &str,
        seen: &mut Seen,
        notes: &mut Vec<String>,
    ) -> Result<Vec<Value>, IntakeError> {
        let mut all = Vec::new();
        let mut total = 0;
        for page in 1..=PAGES {
            let path = match page {
                1 => path.to_string(),
                _ => format!("{path}&page={page}"),
            };
            let answer = self.get_seen(&path, seen).await;
            let value = part(answer, what, notes)?;
            total = total.max(value["total_count"].as_u64().unwrap_or(0) as usize);
            let items = value[key].as_array().cloned().unwrap_or_default();
            let got = items.len();
            all.extend(items);
            if got == 0 || all.len() >= total {
                break;
            }
        }
        if all.len() < total {
            notes.push(format!(
                "Only {} of {total} {what} are shown; a failed one may be missing.",
                all.len()
            ));
        }
        Ok(all)
    }

    pub async fn ready(&self, node_id: &str) -> Result<(), IntakeError> {
        self.write(READY, json!({"id": node_id})).await
    }

    /// Merges only while the head is still `head_sha`.
    pub async fn merge(
        &self,
        node_id: &str,
        head_sha: &str,
        method: MergeMethod,
    ) -> Result<(), IntakeError> {
        let method = match method {
            MergeMethod::Merge => "MERGE",
            MergeMethod::Squash => "SQUASH",
            MergeMethod::Rebase => "REBASE",
        };
        let variables = json!({"id": node_id, "sha": head_sha, "method": method});
        self.write(MERGE, variables).await
    }

    /// Opens a pull request of `head` into `base` and gives its address. Sent once.
    pub async fn create(
        &self,
        repo: &str,
        head: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<String, IntakeError> {
        if !is_repo(repo) {
            return Err(IntakeError::Invalid("not a repository".into()));
        }
        let ask = serde_json::json!({"title": title, "head": head, "base": base, "body": body});
        let url = format!("{API}/repos/{repo}/pulls");
        let request = self.authed(HttpRequest::post_json(url, &ask));
        let once = RetryPolicy {
            max_retries: 0,
            ..RetryPolicy::default()
        };
        let made: Value = send_checked(self.client.as_ref(), SERVICE, request, &once)
            .await?
            .parse_json(SERVICE)?;
        made["html_url"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| IntakeError::Invalid("GitHub gave no address".into()))
    }

    /// The pull request of `branch` of `repo`: there, or in the repository it is a fork of. An
    /// open one, else one made after `since`. A default branch has none.
    pub async fn find(
        &self,
        repo: &str,
        branch: &str,
        since: DateTime<Utc>,
    ) -> Result<Option<PullRef>, IntakeError> {
        if !is_repo(repo) || branch.is_empty() {
            return Ok(None);
        }
        let about = self.get(&format!("/repos/{repo}")).await?;
        if about["default_branch"].as_str() == Some(branch) {
            return Ok(None);
        }
        let owner = repo.split('/').next().unwrap_or_default();
        let mut targets = vec![repo.to_string()];
        if let Some(parent) = about["parent"]["full_name"].as_str() {
            if is_repo(parent) {
                targets.push(parent.to_string());
            }
        }
        let mut older = None;
        for target in targets {
            let path = format!(
                "/repos/{target}/pulls?head={owner}:{}&state=all&sort=created&direction=desc&per_page=10",
                encoded(branch)
            );
            let list = self.get(&path).await?;
            for pull in list.as_array().into_iter().flatten() {
                let Some(number) = pull["number"].as_u64() else {
                    continue;
                };
                // A filter that GitHub does not apply gives every pull request.
                if !is_head_of(pull, owner, branch) {
                    continue;
                }
                let found = PullRef {
                    repo: target.clone(),
                    number,
                };
                if pull["state"] == "open" {
                    return Ok(Some(found));
                }
                if older.is_none() && time(&pull["created_at"]).is_some_and(|at| at >= since) {
                    older = Some(found);
                }
            }
        }
        Ok(older)
    }

    /// Reads it. `full` asks for the review conversations even when nothing seems changed.
    pub async fn read(
        &self,
        pr: &PullRef,
        seen: &mut Seen,
        full: bool,
    ) -> Result<PullRead, IntakeError> {
        let PullRef { repo, number } = pr;
        let (pull, pull_changed) = self
            .get_seen(&format!("/repos/{repo}/pulls/{number}"), seen)
            .await?;
        let sha = pull["head"]["sha"]
            .as_str()
            .filter(|sha| sha.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_default()
            .to_string();
        let mut notes = Vec::new();
        let runs = self
            .get_pages(
                &format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100"),
                "check_runs",
                "checks",
                seen,
                &mut notes,
            )
            .await?;
        let statuses = self
            .get_pages(
                &format!("/repos/{repo}/commits/{sha}/status?per_page=100"),
                "statuses",
                "commit statuses",
                seen,
                &mut notes,
            )
            .await?;
        // Only its ETag matters: it says that a review comment is new or changed.
        let comments = self
            .get_seen(
                &format!(
                    "/repos/{repo}/pulls/{number}/comments?sort=updated&direction=desc&per_page=1"
                ),
                seen,
            )
            .await;
        let comments_changed = matches!(comments, Ok((_, true)));
        if full || pull_changed || comments_changed || seen.graph.is_none() {
            match self.read_graph(pr, seen).await {
                Ok(()) => {}
                Err(error) if is_refused_login(&error) => return Err(error),
                Err(error @ IntakeError::RateLimited { .. }) => return Err(error),
                Err(error) => notes.push(format!("Could not read the review comments: {error}")),
            }
        }
        notes.extend(seen.graph_notes.iter().cloned());
        let graph = seen.graph.clone().unwrap_or_default();
        let repository = &graph["repository"];
        let reviewed = &repository["pullRequest"];

        let mut checks = checks(&runs, &statuses);
        checks.sort_by(|a, b| (a.state, &a.name).cmp(&(b.state, &b.name)));
        let threads = threads(&reviewed["reviewThreads"]["nodes"]);
        let viewer = graph["viewer"]["login"].as_str().unwrap_or_default();
        let mut review_marks: Vec<String> = reviewed["reviews"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["state"] != "PENDING" && r["author"]["login"] != viewer)
            .filter_map(|r| r["id"].as_str().map(str::to_string))
            .collect();
        review_marks.extend(
            threads
                .iter()
                .filter(|t| t.comments.first().is_some_and(|c| c.author != viewer))
                .map(|t| t.id.clone()),
        );

        let changes_requested = changes_requested(reviewed);
        let state = if pull["merged"] == true {
            PullState::Merged
        } else if pull["state"] == "closed" {
            PullState::Closed
        } else if pull["draft"] == true {
            PullState::Draft
        } else {
            PullState::Open
        };
        let merge_state = (state == PullState::Open).then(|| {
            let decision = reviewed["reviewDecision"].as_str();
            let unreviewed = matches!(decision, Some("REVIEW_REQUIRED" | "CHANGES_REQUESTED"));
            let held = checks
                .iter()
                .any(|c| matches!(c.state, CheckState::Failed | CheckState::Running));
            match pull["mergeable_state"].as_str() {
                Some("dirty") => MergeState::Conflicts,
                Some("behind") => MergeState::Behind,
                Some("blocked") if unreviewed => MergeState::ReviewMissing,
                Some("blocked") => MergeState::Blocked,
                Some("unstable") if held => MergeState::Blocked,
                Some("clean" | "has_hooks" | "unstable") => MergeState::Ready,
                _ => MergeState::Checking,
            }
        });
        let head_repo = pull["head"]["repo"]["full_name"].as_str();
        let base_repo = pull["base"]["repo"]["full_name"].as_str();
        let merge_commit = pull["merge_commit_sha"]
            .as_str()
            .filter(|sha| state == PullState::Merged && !sha.is_empty())
            .filter(|sha| sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_string);
        Ok(PullRead {
            merge_commit,
            opened_at: time(&pull["created_at"]),
            node_id: raw(&pull["node_id"]),
            review_marks,
            pull: PullRequest {
                url: pr.url(),
                repo: repo.clone(),
                number: *number,
                title: text(&pull["title"]),
                state,
                branch: text(&pull["head"]["ref"]),
                base_branch: text(&pull["base"]["ref"]),
                head_sha: sha,
                from_fork: head_repo != base_repo,
                merge_state,
                checks,
                threads,
                changes_requested,
                merge_methods: merge_methods(repository),
                fetched_at: Utc::now(),
                notes,
            },
        })
    }

    /// The newest 100 releases of `owner/name`; drafts are not published.
    pub async fn releases(&self, repo: &str) -> Result<Vec<Release>, IntakeError> {
        let list = self.listed(repo, "releases").await?;
        Ok(list
            .iter()
            .filter(|r| r["draft"] != true)
            .map(|r| Release {
                tag: text(&r["tag_name"]),
                name: text(&r["name"]),
                url: raw(&r["html_url"]),
            })
            .filter(|r| !r.tag.is_empty() && r.url.starts_with("https://github.com/"))
            .collect())
    }

    /// The newest 100 tags of `owner/name`, each with the commit it names.
    pub async fn tags(&self, repo: &str) -> Result<Vec<(String, String)>, IntakeError> {
        let list = self.listed(repo, "tags").await?;
        Ok(list
            .iter()
            .map(|t| (text(&t["name"]), raw(&t["commit"]["sha"])))
            .collect())
    }

    async fn listed(&self, repo: &str, what: &str) -> Result<Vec<Value>, IntakeError> {
        if !is_repo(repo) {
            return Ok(Vec::new());
        }
        let answer = self
            .get(&format!("/repos/{repo}/{what}?per_page=100"))
            .await?;
        Ok(answer.as_array().cloned().unwrap_or_default())
    }

    /// The part of the log of an Actions job around the error of its failed step.
    pub async fn log(&self, repo: &str, job: u64) -> Result<JobLog, IntakeError> {
        if !is_repo(repo) {
            return Err(IntakeError::Invalid("not a repository".into()));
        }
        let about = self
            .get(&format!("/repos/{repo}/actions/jobs/{job}"))
            .await?;
        let failed = about["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["conclusion"] == "failure");
        let mut request = self.authed(HttpRequest::get(format!(
            "{API}/repos/{repo}/actions/jobs/{job}/logs"
        )));
        request.keep_tail = Some(LOG_BYTES);
        let mut response = self.client.send(request).await?;
        if (300..400).contains(&response.status) {
            // A signed address of another host, which must not see the token.
            let to = response
                .header("location")
                .filter(|to| to.starts_with("https://"))
                .ok_or(IntakeError::BadResponse {
                    service: SERVICE,
                    message: "the log has no address".into(),
                })?;
            let mut there = HttpRequest::get(to);
            there.keep_tail = Some(LOG_BYTES);
            response = self.client.send(there).await?;
        }
        if !(200..300).contains(&response.status) {
            return Err(refusal(SERVICE, &response));
        }
        let log = String::from_utf8_lossy(&response.body);
        let (started, completed) = match failed {
            Some(step) => (time(&step["started_at"]), time(&step["completed_at"])),
            None => (None, None),
        };
        let (cut, truncated) = cut_log(&log, started, completed);
        Ok(JobLog {
            step: failed.and_then(|s| s["name"].as_str()).map(clean),
            text: cut,
            truncated: truncated || response.body.len() >= LOG_BYTES,
        })
    }
}

fn is_refused_login(error: &IntakeError) -> bool {
    matches!(
        error,
        IntakeError::Status { status: 401, .. } | IntakeError::Refused { status: 401, .. }
    )
}

/// A part that the token may not read, or that fails, leaves a note; the rest stands.
fn part(
    answer: Result<(Value, bool), IntakeError>,
    what: &str,
    notes: &mut Vec<String>,
) -> Result<Value, IntakeError> {
    match answer {
        Ok((value, _)) => Ok(value),
        Err(error) if is_refused_login(&error) => Err(error),
        Err(error @ IntakeError::RateLimited { .. }) => Err(error),
        Err(IntakeError::Status { status: 403, .. }) => {
            notes.push(format!("The GitHub token may not read {what}."));
            Ok(Value::Null)
        }
        Err(error) => {
            notes.push(format!("Could not read {what}: {error}"));
            Ok(Value::Null)
        }
    }
}

/// A value that is not shown, such as an id.
fn raw(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// A value for the panel.
fn text(value: &Value) -> String {
    clean(value.as_str().unwrap_or_default())
}

/// Without the colour sequences of a terminal and without control characters but line breaks
/// and tabs.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next_if_eq(&'[').is_some() {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || matches!(c, '\n' | '\t') {
            out.push(c);
        }
    }
    out
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    value.as_str()?.parse().ok()
}

fn one_line(text: &str, longest: usize) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(longest)
        .collect();
    line.trim().to_string()
}

/// A branch name as a query value.
fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn checks(runs: &[Value], statuses: &[Value]) -> Vec<PullCheck> {
    let mut out = Vec::new();
    for run in runs {
        let state = match (run["status"].as_str(), run["conclusion"].as_str()) {
            (Some("in_progress"), _) => CheckState::Running,
            (Some("completed"), Some("success")) => CheckState::Passed,
            (Some("completed"), Some("neutral" | "skipped" | "stale")) => CheckState::Skipped,
            (Some("completed"), _) => CheckState::Failed,
            _ => CheckState::Queued,
        };
        // The job of an Actions check is named in its address; its id is the same as a rule.
        let job = (run["app"]["slug"] == "github-actions").then(|| {
            let address = run["details_url"].as_str().unwrap_or_default();
            address
                .split_once("/job/")
                .and_then(|(_, job)| job.split(['?', '#', '/']).next()?.parse::<u64>().ok())
                .or_else(|| run["id"].as_u64())
        });
        let job = job.flatten();
        let said: Vec<&str> = ["title", "summary", "text"]
            .iter()
            .filter_map(|key| run["output"][*key].as_str())
            .filter(|part| !part.trim().is_empty())
            .collect();
        let took = time(&run["completed_at"])
            .zip(time(&run["started_at"]))
            .and_then(|(end, start)| u64::try_from((end - start).num_seconds()).ok());
        out.push(PullCheck {
            id: match job {
                Some(job) => format!("job:{job}"),
                None => format!("run:{}", run["id"]),
            },
            name: text(&run["name"]),
            state,
            duration_seconds: took,
            url: run["html_url"].as_str().map(clean),
            text: clean(&said.join("\n\n"))
                .chars()
                .take(CHECK_TEXT_CHARS)
                .collect(),
            has_log: job.is_some(),
        });
    }
    for status in statuses {
        let name = text(&status["context"]);
        out.push(PullCheck {
            id: format!("status:{name}"),
            state: match status["state"].as_str() {
                Some("success") => CheckState::Passed,
                Some("pending") => CheckState::Running,
                _ => CheckState::Failed,
            },
            duration_seconds: None,
            url: status["target_url"].as_str().map(clean),
            text: text(&status["description"]),
            has_log: false,
            name,
        });
    }
    out
}

/// The conversations that are not resolved, by file and line.
fn threads(nodes: &Value) -> Vec<ReviewThread> {
    let mut out: Vec<ReviewThread> = nodes
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["isResolved"] == false)
        .map(|thread| {
            let comments = thread["comments"]["nodes"].as_array();
            ReviewThread {
                id: text(&thread["id"]),
                path: text(&thread["path"]),
                line: thread["line"]
                    .as_u64()
                    .or_else(|| thread["originalLine"].as_u64())
                    .and_then(|line| u32::try_from(line).ok()),
                outdated: thread["isOutdated"] == true,
                url: comments
                    .and_then(|c| c.first())
                    .and_then(|c| c["url"].as_str())
                    .map(clean),
                comments: comments
                    .into_iter()
                    .flatten()
                    .map(|c| ReviewComment {
                        author: text(&c["author"]["login"]),
                        body: text(&c["body"]),
                        at: time(&c["createdAt"]),
                    })
                    .collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    out
}

/// GitHub says so only where reviews are required; elsewhere the last word of each reviewer
/// does. A comment takes nothing back.
fn changes_requested(pull: &Value) -> bool {
    let mut last: BTreeMap<&str, bool> = BTreeMap::new();
    for review in pull["reviews"]["nodes"].as_array().into_iter().flatten() {
        let asks = match review["state"].as_str() {
            Some("CHANGES_REQUESTED") => true,
            Some("APPROVED" | "DISMISSED") => false,
            _ => continue,
        };
        last.insert(review["author"]["login"].as_str().unwrap_or_default(), asks);
    }
    pull["reviewDecision"] == "CHANGES_REQUESTED" || last.values().any(|asks| *asks)
}

/// What the repository allows, the one that GitHub would offer the owner first.
fn merge_methods(repository: &Value) -> Vec<MergeMethod> {
    let mut methods: Vec<(MergeMethod, &str)> = [
        (MergeMethod::Merge, "mergeCommitAllowed", "MERGE"),
        (MergeMethod::Squash, "squashMergeAllowed", "SQUASH"),
        (MergeMethod::Rebase, "rebaseMergeAllowed", "REBASE"),
    ]
    .into_iter()
    .filter(|(_, allowed, _)| repository[*allowed] == true)
    .map(|(method, _, name)| (method, name))
    .collect();
    methods.sort_by_key(|(_, name)| repository["viewerDefaultMergeMethod"] != *name);
    methods.into_iter().map(|(method, _)| method).collect()
}

/// A line of an Actions log: its time, and the words without it and without colours.
fn log_line(line: &str) -> (Option<DateTime<Utc>>, String) {
    let line = line.trim_end_matches('\r').trim_start_matches('\u{feff}');
    let stamped = line
        .split_once(' ')
        .and_then(|(first, rest)| Some((first.parse::<DateTime<Utc>>().ok()?, rest)));
    let (at, rest) = match stamped {
        Some((at, rest)) => (Some(at), rest),
        None => (None, line),
    };
    let mut out = String::new();
    let mut chars = rest.chars();
    let mut length = 0;
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // `ESC [ ... letter`.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        if length == LINE_CHARS {
            out.push('…');
            break;
        }
        if !c.is_control() || c == '\t' {
            out.push(c);
            length += 1;
        }
    }
    (at, out)
}

/// At most 200 lines of the step that ran between `started` and `completed`, around its last
/// error. Says whether something was left out.
pub fn cut_log(
    log: &str,
    started: Option<DateTime<Utc>>,
    completed: Option<DateTime<Utc>>,
) -> (String, bool) {
    // GitHub gives the times of a step in whole seconds.
    let end = completed.map(|at| at + chrono::Duration::seconds(1));
    let inside = |at: DateTime<Utc>| {
        started.is_none_or(|start| at >= start) && end.is_none_or(|end| at < end)
    };
    let all: Vec<&str> = log.lines().collect();
    let mut within = false;
    let mut chosen: Vec<&str> = all
        .iter()
        .copied()
        .filter(|line| {
            let stamp = line
                .split(' ')
                .next()
                .and_then(|first| first.trim_start_matches('\u{feff}').parse().ok());
            // A line without a time belongs to the one before it.
            within = stamp.map_or(within, inside);
            within || started.is_none()
        })
        .collect();
    if chosen.is_empty() {
        chosen = all.clone();
    }
    let error = chosen.iter().rposition(|l| l.contains("##[error]"));
    let stop = error.map_or(chosen.len(), |at| (at + 10).min(chosen.len()));
    let from = stop.saturating_sub(LOG_LINES);
    let mut lines: Vec<String> = chosen[from..stop]
        .iter()
        .map(|line| log_line(line).1.replace("##[error]", ""))
        .filter(|line| line != "##[endgroup]")
        .collect();
    let mut size: usize = lines.iter().map(|l| l.len() + 1).sum();
    let mut first = 0;
    while size > LOG_TEXT_BYTES && first + 1 < lines.len() {
        size -= lines[first].len() + 1;
        first += 1;
    }
    lines.drain(..first);
    let truncated = lines.len() < all.len();
    (lines.join("\n"), truncated)
}
