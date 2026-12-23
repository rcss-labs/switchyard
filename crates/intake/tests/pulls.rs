//! Reading and writing pull requests. GitHub is a stand-in; all data is invented.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use switchyard_intake::pulls::{cut_log, GithubPulls, PullRef, Seen};
use switchyard_intake::{FakeHttp, HttpRequest, HttpResponse, IntakeError, Token};
use switchyard_proto::{CheckState, MergeMethod, MergeState, PullState};

const TOKEN: &str = "ghp_invented";
const API: &str = "https://api.github.com";

fn pulls(http: &Arc<FakeHttp>) -> GithubPulls {
    GithubPulls::new(http.clone(), Token::new(TOKEN))
}

fn pr() -> PullRef {
    PullRef::from_url("https://github.com/acme/tool/pull/7").unwrap()
}

fn pull_json() -> Value {
    json!({"node_id": "PR_1", "number": 7, "title": "Export as CSV", "state": "open",
           "draft": false, "merged": false, "mergeable_state": "blocked",
           "head": {"ref": "csv", "sha": "abc123", "repo": {"full_name": "dana/tool"}},
           "base": {"ref": "main", "repo": {"full_name": "acme/tool"}}})
}

fn threads_json() -> Value {
    let thread = |id: &str, resolved: bool, path: &str, line: u32| {
        json!({"id": id, "isResolved": resolved, "isOutdated": false, "path": path, "line": line,
               "comments": {"nodes": [{"author": {"login": "dana"}, "body": "Handle empty rows",
                   "createdAt": "2026-12-20T10:00:00Z", "url": "https://github.com/acme/tool/pull/7#r1"}]}})
    };
    json!({"data": {"viewer": {"login": "me"}, "repository": {
        "mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false,
        "viewerDefaultMergeMethod": "SQUASH",
        "pullRequest": {"reviewDecision": "REVIEW_REQUIRED",
            "reviews": {"nodes": [{"id": "R_1", "state": "COMMENTED", "author": {"login": "dana"}}]},
            "reviewThreads": {"nodes": [
                thread("T_2", false, "src/z.rs", 4), thread("T_done", true, "src/a.rs", 1),
                thread("T_1", false, "src/a.rs", 9)]}}}}})
}

fn checks_json() -> Value {
    json!({"total_count": 3, "check_runs": [
        {"id": 1, "name": "lint", "status": "completed", "conclusion": "success",
         "started_at": "2026-12-20T10:00:00Z", "completed_at": "2026-12-20T10:00:30Z",
         "app": {"slug": "github-actions"}, "html_url": "https://github.com/acme/tool/runs/1",
         "details_url": "https://github.com/acme/tool/actions/runs/5/job/11", "output": {}},
        {"id": 2, "name": "test", "status": "completed", "conclusion": "failure",
         "started_at": "2026-12-20T10:00:00Z", "completed_at": "2026-12-20T10:02:00Z",
         "app": {"slug": "github-actions"}, "html_url": "https://github.com/acme/tool/runs/2",
         "details_url": "https://github.com/acme/tool/actions/runs/5/job/12", "output": {}},
        {"id": 3, "name": "coverage", "status": "in_progress", "conclusion": null,
         "app": {"slug": "codecov"}, "html_url": "https://github.com/acme/tool/runs/3",
         "output": {"title": "78%", "summary": "Below the goal"}}]})
}

/// Answers with an ETag per address and 304 to a request that carries it.
fn github(request: &HttpRequest, changed: &[&str]) -> HttpResponse {
    let url = request.url.strip_prefix(API).unwrap_or(&request.url);
    let body = if url == "/graphql" {
        return HttpResponse::json(200, &threads_json());
    } else if url.contains("/check-runs") {
        checks_json()
    } else if url.contains("/status") {
        json!({"statuses": [{"context": "ci/deploy", "state": "error", "description": "no quota",
                             "target_url": "https://ci.example.com/9"}]})
    } else if url.contains("/comments") {
        json!([])
    } else {
        pull_json()
    };
    let version = changed.iter().filter(|part| url.contains(**part)).count();
    let etag = format!("\"{}-{version}\"", url.len());
    if request.header_value("If-None-Match") == Some(etag.as_str()) {
        return HttpResponse::json(304, &json!(null));
    }
    HttpResponse::json(200, &body).with_header("ETag", &etag)
}

#[tokio::test]
async fn a_pull_request_is_read_with_its_checks_and_open_conversations() {
    let http = Arc::new(FakeHttp::new(|r| github(r, &[])));
    let read = pulls(&http)
        .read(&pr(), &mut Seen::default(), false)
        .await
        .unwrap();
    let pull = &read.pull;
    assert_eq!(
        (pull.repo.as_str(), pull.number, pull.state),
        ("acme/tool", 7, PullState::Open)
    );
    assert_eq!(
        (pull.branch.as_str(), pull.base_branch.as_str()),
        ("csv", "main")
    );
    assert!(pull.from_fork);
    assert_eq!(pull.merge_state, Some(MergeState::ReviewMissing));
    let checks: Vec<(&str, CheckState, bool)> = pull
        .checks
        .iter()
        .map(|c| (c.name.as_str(), c.state, c.has_log))
        .collect();
    assert_eq!(
        checks,
        vec![
            ("ci/deploy", CheckState::Failed, false),
            ("test", CheckState::Failed, true),
            ("coverage", CheckState::Running, false),
            ("lint", CheckState::Passed, true),
        ]
    );
    assert_eq!(pull.checks[1].duration_seconds, Some(120));
    assert_eq!(pull.checks[1].id, "job:12");
    assert!(pull.checks[2].text.contains("Below the goal"));
    let threads: Vec<(&str, Option<u32>)> = pull
        .threads
        .iter()
        .map(|t| (t.path.as_str(), t.line))
        .collect();
    assert_eq!(threads, vec![("src/a.rs", Some(9)), ("src/z.rs", Some(4))]);
    assert_eq!(
        pull.merge_methods,
        vec![MergeMethod::Squash, MergeMethod::Merge]
    );
}

#[tokio::test]
async fn a_second_read_asks_with_etags_and_skips_the_conversations_when_nothing_changed() {
    let changed: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let now = changed.clone();
    let http = Arc::new(FakeHttp::new(move |r| github(r, &now.lock().unwrap())));
    let client = pulls(&http);
    let mut seen = Seen::default();
    let first = client.read(&pr(), &mut seen, false).await.unwrap();
    let before = http.requests().len();
    let second = client.read(&pr(), &mut seen, false).await.unwrap();
    let again = http.requests()[before..].to_vec();
    assert!(again
        .iter()
        .all(|r| r.header_value("If-None-Match").is_some()));
    assert!(!again.iter().any(|r| r.url.ends_with("/graphql")));
    assert_eq!(second.pull.checks, first.pull.checks);
    assert_eq!(second.pull.threads, first.pull.threads);

    changed.lock().unwrap().push("/comments");
    let before = http.requests().len();
    client.read(&pr(), &mut seen, false).await.unwrap();
    assert!(http.requests()[before..]
        .iter()
        .any(|r| r.url.ends_with("/graphql")));
}

#[tokio::test]
async fn a_token_that_may_not_read_checks_still_reads_the_rest() {
    let http = Arc::new(FakeHttp::new(|r| {
        if r.url.contains("/check-runs") {
            HttpResponse::json(403, &json!({"message": "Resource not accessible"}))
        } else {
            github(r, &[])
        }
    }));
    let read = pulls(&http)
        .read(&pr(), &mut Seen::default(), false)
        .await
        .unwrap();
    assert_eq!(read.pull.checks.len(), 1);
    assert!(read.pull.notes.iter().any(|n| n.contains("checks")));
}

#[tokio::test]
async fn the_pull_request_of_a_fork_branch_is_found_in_the_parent() {
    let http = Arc::new(FakeHttp::new(|r| {
        let url = r.url.strip_prefix(API).unwrap();
        let body = if url == "/repos/dana/tool" {
            json!({"default_branch": "main", "fork": true, "parent": {"full_name": "acme/tool"}})
        } else if url.starts_with("/repos/acme/tool/pulls?head=dana:fix%2Fcsv") {
            let pull = |number: u64, state: &str, at: &str, branch: &str, owner: &str| {
                json!({"number": number, "state": state, "created_at": at, "head":
                       {"ref": branch, "user": {"login": owner},
                        "repo": {"full_name": format!("{owner}/tool")}}})
            };
            // What a filter that did not apply would give comes first.
            json!([
                pull(1, "open", "2026-12-20T00:00:00Z", "develop", "dana"),
                pull(2, "open", "2026-12-20T00:00:00Z", "fix/csv", "evil"),
                pull(3, "closed", "2025-01-01T00:00:00Z", "fix/csv", "dana"),
                pull(7, "open", "2026-12-20T00:00:00Z", "fix/csv", "Dana")
            ])
        } else {
            json!([])
        };
        HttpResponse::json(200, &body)
    }));
    let since: DateTime<Utc> = "2026-12-01T00:00:00Z".parse().unwrap();
    let found = pulls(&http)
        .find("dana/tool", "fix/csv", since)
        .await
        .unwrap();
    assert_eq!(found, Some(pr()));
    assert_eq!(
        pulls(&http).find("dana/tool", "main", since).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn the_log_of_a_failed_job_is_fetched_without_the_token() {
    let http = Arc::new(FakeHttp::new(|r| {
        if r.url.ends_with("/actions/jobs/12") {
            HttpResponse::json(
                200,
                &json!({"steps": [
                    {"name": "Set up", "conclusion": "success",
                     "started_at": "2026-12-20T10:00:00Z", "completed_at": "2026-12-20T10:00:09Z"},
                    {"name": "Run tests", "conclusion": "failure",
                     "started_at": "2026-12-20T10:00:10Z", "completed_at": "2026-12-20T10:00:20Z"}]}),
            )
        } else if r.url.ends_with("/actions/jobs/12/logs") {
            HttpResponse::json(302, &json!(null))
                .with_header("Location", "https://logs.example.net/12?sig=x")
        } else {
            let mut response = HttpResponse::json(200, &json!(null));
            response.body = b"2026-12-20T10:00:01.0000000Z installing\n\
                2026-12-20T10:00:11.0000000Z running 3 tests\n\
                2026-12-20T10:00:12.0000000Z ##[error]rows were empty\n"
                .to_vec();
            response
        }
    }));
    let log = pulls(&http).log("acme/tool", 12).await.unwrap();
    assert_eq!(log.step.as_deref(), Some("Run tests"));
    assert_eq!(log.text, "running 3 tests\nrows were empty");
    let last = http.requests().pop().unwrap();
    assert_eq!(last.url, "https://logs.example.net/12?sig=x");
    assert_eq!(last.header_value("Authorization"), None);
}

#[test]
fn a_long_log_is_cut_to_200_lines_around_the_error_and_long_lines_are_shortened() {
    let mut log = String::new();
    for n in 0..1000 {
        log.push_str(&format!("line {n}\n"));
    }
    log.push_str("\u{1b}[31m##[error]boom\u{1b}[0m\n");
    log.push_str(&"x".repeat(20_000_000));
    for n in 0..500 {
        log.push_str(&format!("\ncleanup {n}"));
    }
    let (text, truncated) = cut_log(&log, None, None);
    assert!(truncated);
    assert!(text.lines().count() <= 200);
    assert!(text.contains("boom") && text.contains("line 999"));
    assert!(!text.contains("cleanup 100") && !text.contains('\u{1b}'));
    assert!(text.len() < 40_000);
}

#[tokio::test]
async fn a_merge_is_sent_once_with_the_commit_that_was_shown() {
    let http = Arc::new(FakeHttp::new(|_| {
        HttpResponse::json(
            200,
            &json!({"errors": [{"message": "Head branch was modified"}]}),
        )
    }));
    let error = pulls(&http)
        .merge("PR_1", "abc123", MergeMethod::Squash)
        .await
        .unwrap_err();
    assert!(
        matches!(error, IntakeError::Refused { ref reason, .. } if reason == "Head branch was modified")
    );
    let sent = http.requests();
    assert_eq!(sent.len(), 1);
    let body = sent[0].body_json().unwrap();
    assert_eq!(
        body["variables"],
        json!({"id": "PR_1", "sha": "abc123", "method": "SQUASH"})
    );
}
