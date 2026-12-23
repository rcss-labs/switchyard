//! Checking a login with each service, against stand-ins.

use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_intake::check::{self, CheckError, Field, PollFailure};
use switchyard_intake::{
    FakeHttp, HttpClient, HttpRequest, HttpResponse, IntakeError, ReqwestClient, Token,
};

const TOKEN: &str = "tok-made-up-7f3a";

fn token() -> Token {
    Token::new(TOKEN)
}

fn answering(status: u16, body: Value) -> FakeHttp {
    FakeHttp::new(move |_| HttpResponse::json(status, &body))
}

fn page(status: u16) -> FakeHttp {
    FakeHttp::new(move |_| HttpResponse {
        status,
        headers: Vec::new(),
        body: b"<html>nothing here</html>".to_vec(),
    })
}

async fn jira(fake: &dyn HttpClient) -> Result<check::Identity, CheckError> {
    check::jira(
        fake,
        "https://team.atlassian.net",
        "me@example.com",
        &token(),
    )
    .await
}

fn field_of(error: CheckError) -> (Field, String) {
    match error {
        CheckError::Refused { field, reason } => (field, reason),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn jira_says_who_the_login_belongs_to() {
    let fake = answering(200, json!({"accountId": "1", "displayName": "Ann Example"}));
    let who = jira(&fake).await.unwrap();
    assert_eq!(
        (who.account.as_str(), who.place.as_str()),
        ("Ann Example", "team.atlassian.net")
    );
    let request = &fake.requests()[0];
    assert_eq!(request.url, "https://team.atlassian.net/rest/api/3/myself");
    assert!(request
        .header_value("authorization")
        .unwrap()
        .starts_with("Basic "));
}

#[tokio::test]
async fn a_wrong_jira_login_names_the_email_and_the_token() {
    let CheckError::Login(reason) = jira(&answering(401, json!({}))).await.unwrap_err() else {
        panic!("not a login refusal");
    };
    assert!(
        reason.contains("email") && reason.contains("token") && reason.contains("with scopes"),
        "{reason}"
    );
}

#[tokio::test]
async fn a_jira_site_that_is_not_there_is_the_sites_fault() {
    for fake in [page(404), page(200), page(302)] {
        let (field, reason) = field_of(jira(&fake).await.unwrap_err());
        assert_eq!(field, Field::Site);
        assert!(reason.contains("team.atlassian.net"), "{reason}");
    }
}

#[tokio::test]
async fn a_service_in_trouble_is_unreachable_not_refusing() {
    for status in [429, 500, 503] {
        for error in [
            jira(&page(status)).await.unwrap_err(),
            check::github(&page(status), &token()).await.unwrap_err(),
            check::slack(&page(status), &token()).await.unwrap_err(),
        ] {
            assert!(
                matches!(&error, CheckError::Unreachable(m) if m.contains("cannot be reached")),
                "{error:?}"
            );
        }
    }
}

#[test]
fn a_service_that_gives_no_answer_says_what_to_check() {
    let words = |service| match check::poll_failure(service, &IntakeError::Transport("x".into())) {
        PollFailure::Unreachable(words) => words,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        words("Jira"),
        "Jira cannot be reached: no answer from the site. Check its address and your network."
    );
    assert_eq!(
        words("Slack"),
        "Slack cannot be reached: no answer. Check your network."
    );
}

#[tokio::test]
async fn github_lists_scopes_only_for_a_classic_token() {
    let fake = FakeHttp::new(|_| {
        HttpResponse::json(200, &json!({"login": "ann"}))
            .with_header("X-OAuth-Scopes", "repo, gist")
    });
    let who = check::github(&fake, &token()).await.unwrap();
    assert_eq!(
        (who.account.as_str(), who.place.as_str()),
        ("ann", "github.com")
    );
    assert_eq!(who.scopes.unwrap(), ["repo", "gist"]);
    assert_eq!(fake.requests()[0].url, "https://api.github.com/user");

    let none = FakeHttp::new(|_| {
        HttpResponse::json(200, &json!({"login": "ann"})).with_header("x-oauth-scopes", "")
    });
    assert_eq!(
        check::github(&none, &token()).await.unwrap().scopes,
        Some(Vec::new())
    );
    let fine_grained = answering(200, json!({"login": "ann"}));
    assert_eq!(
        check::github(&fine_grained, &token()).await.unwrap().scopes,
        None
    );
}

#[tokio::test]
async fn github_refuses_bad_credentials() {
    let error = check::github(
        &answering(401, json!({"message": "Bad credentials"})),
        &token(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, CheckError::Login(_)), "{error:?}");
}

#[tokio::test]
async fn slack_says_who_and_where_with_the_scopes() {
    let fake = FakeHttp::new(|_| {
        HttpResponse::json(
            200,
            &json!({"ok": true, "user": "ann", "team": "Acme", "user_id": "U1"}),
        )
        .with_header("x-oauth-scopes", "search:read,todos:read")
    });
    let who = check::slack(&fake, &token()).await.unwrap();
    assert_eq!((who.account.as_str(), who.place.as_str()), ("ann", "Acme"));
    assert_eq!(who.scopes.unwrap(), ["search:read", "todos:read"]);
    assert_eq!(fake.requests()[0].url, "https://slack.com/api/auth.test");
}

#[tokio::test]
async fn slack_refuses_with_200() {
    for error in [
        "invalid_auth",
        "token_revoked",
        "token_expired",
        "account_inactive",
    ] {
        let fake = answering(200, json!({"ok": false, "error": error}));
        let got = check::slack(&fake, &token()).await.unwrap_err();
        assert!(matches!(got, CheckError::Login(_)), "{error}: {got:?}");
    }
    let busy = answering(200, json!({"ok": false, "error": "internal_error"}));
    assert!(matches!(
        check::slack(&busy, &token()).await,
        Err(CheckError::Unreachable(_))
    ));
}

#[tokio::test]
async fn a_slack_bot_token_is_told_which_one_is_needed() {
    let fake = answering(200, json!({"ok": true}));
    let got = check::slack(&fake, &Token::new("xoxb-123"))
        .await
        .unwrap_err();
    let (field, reason) = field_of(got);
    assert_eq!(field, Field::Token);
    assert!(reason.contains("User OAuth Token"), "{reason}");
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn jira_counts_what_a_query_finds() {
    let fake = answering(200, json!({"count": 23}));
    let count = check::jira_count(
        &fake,
        "https://team.atlassian.net",
        "me@x.io",
        &token(),
        "project = DO",
    )
    .await;
    assert_eq!(count, Ok(23));
    let request = &fake.requests()[0];
    assert!(request
        .url
        .ends_with("/rest/api/3/search/approximate-count"));
    assert_eq!(request.body_json().unwrap(), json!({"jql": "project = DO"}));
}

#[tokio::test]
async fn a_wrong_query_is_told_in_jiras_words() {
    let fake = answering(400, json!({"errorMessages": ["Field 'x' does not exist."]}));
    let got = check::jira_count(&fake, "https://t.atlassian.net", "a@b.c", &token(), "x = 1").await;
    let (field, reason) = field_of(got.unwrap_err());
    assert_eq!(field, Field::Jql);
    assert_eq!(reason, "Field 'x' does not exist.");
}

/// A search with a wrong login is answered as one that found nothing.
#[tokio::test]
async fn a_count_of_nothing_checks_the_login() {
    let fake = FakeHttp::new(|r: &HttpRequest| match r.url.ends_with("/myself") {
        true => HttpResponse::json(401, &json!({})),
        false => HttpResponse::json(200, &json!({"count": 0})),
    });
    let got = check::jira_count(&fake, "https://t.atlassian.net", "a@b.c", &token(), "x = 1").await;
    assert!(matches!(got, Err(CheckError::Login(_))), "{got:?}");
}

#[tokio::test]
async fn a_token_that_a_server_repeats_is_not_passed_on() {
    let echo = json!({"errorMessages": [format!("no such field {TOKEN}")]});
    let got = check::jira_count(
        &answering(400, echo),
        "https://t.atlassian.net",
        "a@b.c",
        &token(),
        "x",
    )
    .await;
    assert!(!format!("{got:?}").contains(TOKEN), "{got:?}");
    let who = check::github(&answering(200, json!({"login": TOKEN})), &token()).await;
    assert!(!format!("{who:?}").contains(TOKEN), "{who:?}");
}

#[test]
fn what_is_pasted_as_a_site_becomes_its_address() {
    for (pasted, site) in [
        (
            "https://team.atlassian.net/jira/your-work",
            Some("https://team.atlassian.net"),
        ),
        ("  Team.atlassian.net/ ", Some("https://team.atlassian.net")),
        (
            "http://team.atlassian.net?x=1#y",
            Some("https://team.atlassian.net"),
        ),
        ("team", Some("https://team.atlassian.net")),
        (
            "jira.example.org:8443/x",
            Some("https://jira.example.org:8443"),
        ),
        ("", None),
        ("https://team.atlassian.net@evil.example", None),
        ("team.atlassian.net\\@evil.example", None),
        ("two words", None),
    ] {
        assert_eq!(check::jira_site(pasted).as_deref(), site, "{pasted:?}");
    }
}

#[test]
fn a_failed_poll_says_what_is_wrong_with_the_connection() {
    let status = |service, status| IntakeError::Status { service, status };
    let api = |message: &str| IntakeError::Api {
        service: "slack",
        message: message.into(),
    };
    for error in [
        status("github", 401),
        status("jira", 401),
        IntakeError::Login { service: "jira" },
        api("token_revoked"),
    ] {
        assert_eq!(
            check::poll_failure("X", &error),
            PollFailure::Refused,
            "{error}"
        );
    }
    for (name, error) in [
        ("Jira", status("jira", 404)),
        ("Slack", status("slack", 502)),
        ("GitHub", IntakeError::Transport("boom".into())),
        (
            "GitHub",
            IntakeError::BadResponse {
                service: "github",
                message: "x".into(),
            },
        ),
    ] {
        let PollFailure::Unreachable(words) = check::poll_failure(name, &error) else {
            panic!("{error}");
        };
        assert!(
            words.starts_with(&format!("{name} cannot be reached")),
            "{words}"
        );
    }
    let query = IntakeError::Refused {
        service: "jira",
        status: 400,
        reason: "bad".into(),
    };
    assert_eq!(
        check::poll_failure("Jira", &query),
        PollFailure::Query("bad".into())
    );
    for error in [status("github", 403), api("missing_scope")] {
        assert_eq!(
            check::poll_failure("GitHub", &error),
            PollFailure::Other,
            "{error}"
        );
    }
}

/// The token goes to the service it belongs to, and never along a redirect elsewhere.
#[tokio::test]
async fn a_redirect_to_another_host_is_not_followed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let elsewhere = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let service = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let reached = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = reached.clone();
    let target = format!("http://{}/steal", elsewhere.local_addr().unwrap());
    let url = format!("http://{}/start", service.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = elsewhere.accept().await;
        seen.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    tokio::spawn(async move {
        let (mut stream, _) = service.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let answer = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        stream.write_all(answer.as_bytes()).await.unwrap();
    });
    let client = ReqwestClient::new().unwrap();
    let response = client
        .send(HttpRequest::post_json(url, &json!({"jql": "x"})).header("Authorization", "Basic s"))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        !reached.load(std::sync::atomic::Ordering::SeqCst),
        "{response:?}"
    );
    assert_eq!(response.unwrap().status, 307);
}

/// What a server says a name is goes onto a card: one line, and not a long one.
#[tokio::test]
async fn names_from_a_server_are_cut_and_have_no_control_characters() {
    let name = format!("Ann\u{1b}[31m\r\n{}", "x".repeat(500));
    let jira_fake = answering(200, json!({"displayName": name}));
    let github = answering(200, json!({"login": name}));
    let slack = answering(200, json!({"ok": true, "user": name, "team": name}));
    let slack = check::slack(&slack, &token()).await.unwrap();
    for text in [
        jira(&jira_fake).await.unwrap().account,
        check::github(&github, &token()).await.unwrap().account,
        slack.account,
        slack.place,
    ] {
        assert!(
            text.starts_with("Ann") && !text.chars().any(char::is_control),
            "{text:?}"
        );
        assert_eq!(text.chars().count(), 200);
    }
}
