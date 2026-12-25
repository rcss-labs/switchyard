//! Whether a service accepts a login, and what a failed poll says about it.

use crate::error::IntakeError;
use crate::http::{HttpClient, HttpRequest, HttpResponse};
use crate::source::Token;
use base64::Engine;
use serde_json::{json, Value};

/// Who a token belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub account: String,
    pub place: String,
    /// The permissions of the token, when the service lists them.
    pub scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Token,
    Site,
    Email,
    Jql,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// The service does not accept the login.
    Login(String),
    /// Something else that was entered is wrong.
    Refused {
        field: Field,
        reason: String,
    },
    Unreachable(String),
}

/// What a failed poll says about the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollFailure {
    Refused,
    Unreachable(String),
    /// The service answered, but not to this query.
    Query(String),
    Other,
}

/// The errors of Slack that mean the token is no good any more.
const SLACK_LOGIN_ERRORS: &[&str] = &[
    "invalid_auth",
    "not_authed",
    "token_revoked",
    "token_expired",
    "account_inactive",
];

pub const JIRA_LOGIN_REFUSED: &str = "Jira did not accept the email and token. Check both; a \
                                      token made \"with scopes\" does not work here.";

/// `service` is the name the owner knows it by: a transport error does not say which it was.
pub fn poll_failure(service: &str, error: &IntakeError) -> PollFailure {
    let cannot = |why: &str| PollFailure::Unreachable(cannot_reach(service, why));
    match error {
        IntakeError::Login { .. } => PollFailure::Refused,
        // A Yumdrake refusal carries Yumdrake's reason: without one, something else answered.
        IntakeError::Status {
            service: "yumdrake",
            status,
        } => cannot(&answered(*status)),
        IntakeError::Status { status: 401, .. } | IntakeError::Refused { status: 401, .. } => {
            PollFailure::Refused
        }
        // Yumdrake answers 403 only to a login that may not look at runs any more.
        IntakeError::Refused {
            service: "yumdrake",
            status: 403,
            ..
        } => PollFailure::Refused,
        IntakeError::Api { message, .. } if SLACK_LOGIN_ERRORS.contains(&message.as_str()) => {
            PollFailure::Refused
        }
        IntakeError::Refused {
            service: "jira",
            status: 400,
            reason,
        } => PollFailure::Query(reason.clone()),
        IntakeError::Transport(_) => cannot(""),
        IntakeError::Unavailable { .. } => PollFailure::Unreachable(error.to_string()),
        IntakeError::BadResponse { .. } => cannot("its answer was not understood"),
        IntakeError::Status { status, .. } | IntakeError::Refused { status, .. }
            if *status >= 500 || (service == "Jira" && *status == 404) =>
        {
            cannot(&answered(*status))
        }
        _ => PollFailure::Other,
    }
}

fn cannot_reach(service: &str, why: &str) -> String {
    match why {
        "" if service == "Jira" => cannot_reach(
            service,
            "no answer from the site. Check its address and your network",
        ),
        "" => cannot_reach(service, "no answer. Check your network"),
        why => format!("{service} cannot be reached: {why}."),
    }
}

fn answered(status: u16) -> String {
    format!("it answered HTTP {status}")
}

/// Takes the token out of text that came from a server.
pub(crate) fn scrubbed(text: &str, token: &Token) -> String {
    match token.expose() {
        "" => text.to_string(),
        secret => text.replace(secret, "[token]"),
    }
}

const LONGEST_NAME: usize = 200;

/// A name from a server, as a card can show it.
fn shown(text: &str, token: &Token) -> String {
    let text = scrubbed(text, token);
    let printable = text.chars().filter(|c| !c.is_control());
    printable.take(LONGEST_NAME).collect()
}

/// The base URL of the site in what was pasted: always https, and only the host of an address.
pub fn jira_site(pasted: &str) -> Option<String> {
    let pasted = pasted.trim();
    let rest = match pasted.split_once("://") {
        Some((scheme, rest)) if matches!(&*scheme.to_ascii_lowercase(), "http" | "https") => rest,
        Some(_) => return None,
        None => pasted,
    };
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port.parse::<u16>().ok()?)),
        None => (host.as_str(), None),
    };
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !name.split('.').all(label) {
        return None;
    }
    let domain = if name.contains('.') {
        ""
    } else {
        ".atlassian.net"
    };
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("https://{name}{domain}{port}"))
}

/// `scheme://host[:port]` of what was pasted, in lower case. A token travels in the clear only
/// to this computer, so `http` to any other host is `None`.
pub fn yumdrake_server(pasted: &str) -> Option<String> {
    let pasted = pasted.trim();
    let (scheme, rest) = pasted.split_once("://").unwrap_or(("https", pasted));
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
        .to_ascii_lowercase();
    // The colons inside the brackets of an IPv6 address name no port.
    let (name, port) = match host.strip_prefix('[') {
        Some(inside) => {
            let (address, after) = inside.split_once(']')?;
            address.parse::<std::net::Ipv6Addr>().ok()?;
            let port = match after {
                "" => None,
                after => Some(after.strip_prefix(':')?),
            };
            (address, port)
        }
        None => match host.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host.as_str(), None),
        },
    };
    let port = match port {
        Some(port) => Some(port.parse::<u16>().ok()?),
        None => None,
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let label = |l: &str| !l.is_empty() && l.chars().all(plain);
    if !host.starts_with('[') && !name.split('.').all(label) {
        return None;
    }
    let loopback = is_loopback(name);
    match scheme.as_str() {
        "https" => {}
        "http" if loopback => {}
        _ => return None,
    }
    // The default port names no other server, and the apps leave it out.
    let host = match (scheme.as_str(), port) {
        ("https", Some(443)) | ("http", Some(80)) => host
            .rsplit_once(':')
            .map_or(host.as_str(), |(name, _)| name),
        _ => host.as_str(),
    };
    Some(format!("{scheme}://{host}"))
}

fn is_loopback(name: &str) -> bool {
    name == "localhost"
        || name.ends_with(".localhost")
        // `::ffff:127.0.0.1` is the loopback of IPv4, too.
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.to_canonical().is_loopback())
}

/// Whether a server, as [`yumdrake_server`] writes it, is on the computer that asks.
pub fn yumdrake_on_this_computer(server: &str) -> bool {
    let host = server.split_once("://").map_or(server, |(_, host)| host);
    let name = match host.strip_prefix('[') {
        Some(inside) => inside.split_once(']').map(|(address, _)| address),
        None => host.split(':').next(),
    };
    name.is_some_and(is_loopback)
}

/// Who a Yumdrake token belongs to and what it may do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct YumdrakeIdentity {
    pub identity: Identity,
    pub user_id: i64,
    pub token_id: Option<i64>,
    pub read_only: bool,
    /// Whether the token may read logs anywhere.
    pub may_view_logs: bool,
}

pub async fn yumdrake(
    client: &dyn HttpClient,
    server: &str,
    token: &Token,
) -> Result<YumdrakeIdentity, CheckError> {
    let site = |reason: &str| CheckError::Refused {
        field: Field::Site,
        reason: reason.into(),
    };
    let server = yumdrake_server(server).ok_or_else(|| {
        // An address that would do with https has only the wrong scheme.
        let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
        site(match yumdrake_server(rest) {
            Some(_) => "The server's address has to start with https://.",
            None => "The server's address cannot be read.",
        })
    })?;
    let request = HttpRequest::get(format!("{server}/api/v1/me"))
        .header("Authorization", format!("Bearer {}", token.expose()))
        .header("Accept", "application/json");
    let response = ask(client, "Yumdrake", request).await?;
    let me = body(&response);
    let other = || site("This address is not a Yumdrake server.");
    match response.status {
        200 => {}
        // Whatever stands in front of the server can refuse too, and says it in its own way.
        401 if me["error"]["message"].is_string() => {
            return Err(CheckError::Login(
                "Yumdrake no longer accepts this token.".into(),
            ))
        }
        403 => {
            let said = me["error"]["message"].as_str().ok_or_else(other)?;
            // The token is accepted: it is the server that says why it may not be used.
            return Err(CheckError::Refused {
                field: Field::Token,
                reason: shown(said, token),
            });
        }
        _ => return Err(other()),
    }
    let name = ["name", "email"]
        .iter()
        .find_map(|k| me[*k].as_str().filter(|v| !v.is_empty()));
    // Asked with a token, Yumdrake always says what that token may do.
    let own = &me["token"];
    let (Some(user_id), Some(name), true) = (me["id"].as_i64(), name, own.is_object()) else {
        return Err(other());
    };
    let mut grants = own["grants"].as_array().into_iter().flatten();
    Ok(YumdrakeIdentity {
        identity: Identity {
            account: shown(name, token),
            place: crate::yumdrake::host_of(&server).to_string(),
            scopes: None,
        },
        user_id,
        token_id: own["id"].as_i64(),
        read_only: own["read_only"] == true,
        // Only a limited token lists what it may do.
        may_view_logs: own["access"] != "limited"
            || grants.any(|grant| grant["action"] == "view_logs"),
    })
}

/// One request of a check: no retries, so that the owner is not kept waiting.
async fn ask(
    client: &dyn HttpClient,
    service: &str,
    request: HttpRequest,
) -> Result<HttpResponse, CheckError> {
    let response = client
        .send(request)
        .await
        .map_err(|_| CheckError::Unreachable(cannot_reach(service, "")))?;
    match response.status {
        429 => Err(CheckError::Unreachable(cannot_reach(
            service,
            "it asks to wait before the next request",
        ))),
        status if status >= 500 => Err(CheckError::Unreachable(cannot_reach(
            service,
            &answered(status),
        ))),
        _ => Ok(response),
    }
}

fn body(response: &HttpResponse) -> Value {
    serde_json::from_slice(&response.body).unwrap_or(Value::Null)
}

fn jira_request(request: HttpRequest, email: &str, token: &Token) -> HttpRequest {
    let raw = format!("{email}:{}", token.expose());
    let encoded = base64::engine::general_purpose::STANDARD.encode(raw);
    request
        .header("Authorization", format!("Basic {encoded}"))
        .header("Accept", "application/json")
}

/// The site as the owner knows it.
pub fn jira_place(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    base.strip_prefix("https://").unwrap_or(base).to_string()
}

fn jira_base(base_url: &str) -> Result<&str, CheckError> {
    let base = base_url.trim().trim_end_matches('/');
    match base.starts_with("https://") {
        true => Ok(base),
        false => Err(CheckError::Refused {
            field: Field::Site,
            reason: "The site's address has to start with https://.".into(),
        }),
    }
}

/// What a Jira answer means when it is not the one asked for.
fn jira_refusal(base_url: &str, status: u16) -> CheckError {
    let place = jira_place(base_url);
    let site = |reason: String| CheckError::Refused {
        field: Field::Site,
        reason,
    };
    match status {
        401 => CheckError::Login(JIRA_LOGIN_REFUSED.into()),
        403 => CheckError::Login("Jira refused this account (HTTP 403).".into()),
        404 => site(format!("There is no Jira site at {place}.")),
        300..=399 => site(format!(
            "{place} sends Jira's requests to another address. Enter the site's own address."
        )),
        _ => site(format!("{place} did not answer like a Jira site.")),
    }
}

pub async fn jira(
    client: &dyn HttpClient,
    base_url: &str,
    email: &str,
    token: &Token,
) -> Result<Identity, CheckError> {
    let base = jira_base(base_url)?;
    let request = HttpRequest::get(format!("{base}/rest/api/3/myself"));
    let response = ask(client, "Jira", jira_request(request, email, token)).await?;
    let me = body(&response);
    let name = ["displayName", "emailAddress", "accountId"]
        .iter()
        .find_map(|k| me[*k].as_str().filter(|v| !v.is_empty()));
    match (response.status, name) {
        (200, Some(name)) => Ok(Identity {
            account: shown(name, token),
            place: jira_place(base),
            scopes: None,
        }),
        (status, _) => Err(jira_refusal(base, status)),
    }
}

/// How many tickets a query finds.
pub async fn jira_count(
    client: &dyn HttpClient,
    base_url: &str,
    email: &str,
    token: &Token,
    jql: &str,
) -> Result<u64, CheckError> {
    let base = jira_base(base_url)?;
    let url = format!("{base}/rest/api/3/search/approximate-count");
    let request = HttpRequest::post_json(url, &json!({ "jql": jql }));
    let response = ask(client, "Jira", jira_request(request, email, token)).await?;
    if response.status == 400 {
        let messages = body(&response);
        let said: Vec<&str> = messages["errorMessages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let line = scrubbed(&said.join(" "), token).replace(char::is_control, " ");
        let reason = match line.trim() {
            "" => "Jira does not understand this query.".to_string(),
            line => line.chars().take(300).collect(),
        };
        return Err(CheckError::Refused {
            field: Field::Jql,
            reason,
        });
    }
    match (response.status, body(&response)["count"].as_u64()) {
        (200, Some(count)) => {
            // Jira answers a wrong login as a query that found nothing.
            if count == 0 {
                jira(client, base, email, token).await?;
            }
            Ok(count)
        }
        (status, _) => Err(jira_refusal(base, status)),
    }
}

pub async fn github(client: &dyn HttpClient, token: &Token) -> Result<Identity, CheckError> {
    let request = HttpRequest::get(format!("{}/user", crate::github::DEFAULT_API_BASE))
        .header("Authorization", format!("Bearer {}", token.expose()))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    let response = ask(client, "GitHub", request).await?;
    if response.status == 401 {
        return Err(CheckError::Login(
            "GitHub did not accept this token.".into(),
        ));
    }
    let login = body(&response)["login"].as_str().map(str::to_string);
    let (200, Some(login)) = (response.status, login) else {
        // A rate limit or a block answers 403; neither says the token is wrong.
        let why = answered(response.status);
        return Err(CheckError::Unreachable(cannot_reach("GitHub", &why)));
    };
    Ok(Identity {
        account: shown(&login, token),
        place: "github.com".into(),
        scopes: scopes(&response, token),
    })
}

/// `x-oauth-scopes`. A token for which the service lists none is another thing than a token
/// without the header: that one's permissions are not known.
fn scopes(response: &HttpResponse, token: &Token) -> Option<Vec<String>> {
    let listed = response.header("x-oauth-scopes")?;
    let each = listed.split(',').map(str::trim).filter(|s| !s.is_empty());
    Some(each.map(|s| scrubbed(s, token)).collect())
}

pub async fn slack(client: &dyn HttpClient, token: &Token) -> Result<Identity, CheckError> {
    if token.expose().starts_with("xoxb-") {
        return Err(CheckError::Refused {
            field: Field::Token,
            reason:
                "This is a bot token, which cannot list your reactions. Copy the User OAuth Token \
                     (it starts with xoxp-)."
                    .into(),
        });
    }
    let url = format!("{}/auth.test", crate::slack::DEFAULT_API_BASE);
    let request =
        HttpRequest::get(url).header("Authorization", format!("Bearer {}", token.expose()));
    let response = ask(client, "Slack", request).await?;
    let answer = body(&response);
    if response.status == 200 && answer["ok"] == true {
        let text = |k: &str| shown(answer[k].as_str().unwrap_or(""), token);
        return Ok(Identity {
            account: text("user"),
            place: text("team"),
            scopes: scopes(&response, token),
        });
    }
    match answer["error"].as_str() {
        Some(error) if SLACK_LOGIN_ERRORS.contains(&error) => Err(CheckError::Login(format!(
            "Slack did not accept this token ({error})."
        ))),
        _ if response.status == 401 => {
            Err(CheckError::Login("Slack did not accept this token.".into()))
        }
        Some(error) => Err(CheckError::Unreachable(cannot_reach(
            "Slack",
            &format!("it answered {}", scrubbed(error, token)),
        ))),
        None => Err(CheckError::Unreachable(cannot_reach(
            "Slack",
            &answered(response.status),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_under_localhost_and_mapped_loopback_are_this_computer() {
        for typed in [
            "http://yum.localhost:8080",
            "http://[::ffff:127.0.0.1]:8080",
        ] {
            let server = yumdrake_server(typed).unwrap_or_else(|| panic!("{typed} refused"));
            assert!(yumdrake_on_this_computer(&server), "{typed}");
        }
        for typed in ["https://localhost.example.com", "https://[::ffff:10.0.0.1]"] {
            assert!(!yumdrake_on_this_computer(typed), "{typed}");
        }
    }

    use crate::http::FakeHttp;

    const TOKEN: &str = "ymd_made_up_token";

    fn me(token: Value) -> Value {
        json!({"id": 2, "email": "dana@example.com", "name": "Dana", "source": "local",
               "admin": false, "grants": [], "token": token})
    }

    async fn checked(status: u16, body: Value) -> Result<YumdrakeIdentity, CheckError> {
        let fake = FakeHttp::new(move |_| HttpResponse::json(status, &body));
        yumdrake(&fake, "https://yum.example.com:8443", &Token::new(TOKEN)).await
    }

    #[test]
    fn a_pasted_address_becomes_one_server() {
        for (pasted, server) in [
            (
                "https://Yum.Example.com:8443/runs/12?x=1",
                "https://yum.example.com:8443",
            ),
            (
                "https://me:pw@yum.example.com:8443/",
                "https://yum.example.com:8443",
            ),
            (" yum.example.com ", "https://yum.example.com"),
            ("http://localhost:18280", "http://localhost:18280"),
            ("http://127.0.0.1:18280/cli", "http://127.0.0.1:18280"),
            ("http://[::1]:18280", "http://[::1]:18280"),
        ] {
            assert_eq!(yumdrake_server(pasted).as_deref(), Some(server), "{pasted}");
        }
        // The default port names no other server.
        for (pasted, server) in [
            ("https://yum.example.com:443/cli", "https://yum.example.com"),
            ("yum.example.com:0443", "https://yum.example.com"),
            ("http://localhost:80", "http://localhost"),
            ("https://[::1]:443", "https://[::1]"),
            ("https://yum.example.com:80", "https://yum.example.com:80"),
            ("http://localhost:443", "http://localhost:443"),
        ] {
            assert_eq!(yumdrake_server(pasted).as_deref(), Some(server), "{pasted}");
        }
        for refused in [
            "http://yum.example.com",
            "http://127.0.0.1.example.com",
            "http://localhost@yum.example.com",
            "ftp://yum.example.com",
            "https://",
            "https://yum.example.com:port",
            "https://yum example.com",
            "",
        ] {
            assert_eq!(yumdrake_server(refused), None, "{refused}");
        }
    }

    #[tokio::test]
    async fn a_login_says_who_it_is_and_what_it_may_do() {
        let limited = |grants: Value| {
            me(json!({"id": 7, "access": "limited", "read_only": true, "grants": grants}))
        };
        let grant = |action: &str| json!({"action": action, "label": "dev", "environment": "", "folder_id": 0});
        let fake =
            FakeHttp::new(move |_| HttpResponse::json(200, &limited(json!([grant("view_logs")]))));
        let found = yumdrake(&fake, "https://yum.example.com:8443", &Token::new(TOKEN))
            .await
            .unwrap();
        assert_eq!(found.identity.account, "Dana");
        assert_eq!(found.identity.place, "yum.example.com:8443");
        assert_eq!((found.user_id, found.token_id), (2, Some(7)));
        assert!(found.read_only && found.may_view_logs);
        let sent = &fake.requests()[0];
        assert_eq!(sent.url, "https://yum.example.com:8443/api/v1/me");
        assert_eq!(
            sent.header_value("authorization"),
            Some("Bearer ymd_made_up_token")
        );

        let without = checked(200, limited(json!([grant("run")]))).await.unwrap();
        assert!(!without.may_view_logs);
        // The grants of the person are not those of the token.
        let mut of_person = limited(json!([]));
        of_person["grants"] = json!([grant("view_logs")]);
        assert!(!checked(200, of_person).await.unwrap().may_view_logs);
        let full = me(json!({"id": 8, "access": "full", "read_only": false, "grants": []}));
        let full = checked(200, full).await.unwrap();
        assert!(full.may_view_logs && !full.read_only);
    }

    #[tokio::test]
    async fn a_refused_login_and_a_page_that_is_no_yumdrake_are_told_apart() {
        let refused = json!({"error": {"code": "unauthorized", "message": "sign in"}});
        assert!(matches!(
            checked(401, refused).await,
            Err(CheckError::Login(_))
        ));
        let forbidden =
            json!({"error": {"code": "forbidden", "message": "your account is disabled"}});
        assert_eq!(
            checked(403, forbidden).await,
            Err(CheckError::Refused {
                field: Field::Token,
                reason: "your account is disabled".into(),
            })
        );
        let elsewhere = Err(CheckError::Refused {
            field: Field::Site,
            reason: "This address is not a Yumdrake server.".into(),
        });
        let page = FakeHttp::new(|_| HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: b"<html>hello</html>".to_vec(),
        });
        let token = Token::new(TOKEN);
        assert_eq!(
            yumdrake(&page, "https://yum.example.com", &token).await,
            elsewhere
        );
        assert_eq!(checked(404, json!({})).await, elsewhere);
        // A gateway in front of the server refuses too, but not in Yumdrake's words.
        assert_eq!(
            checked(401, json!({"message": "Unauthorized"})).await,
            elsewhere
        );
        assert_eq!(checked(403, json!({})).await, elsewhere);
        assert!(matches!(
            checked(502, json!({})).await,
            Err(CheckError::Unreachable(_))
        ));
        // Nothing is sent where the token would travel in the clear.
        let fake = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
        let plain = yumdrake(&fake, "http://yum.example.com", &token).await;
        assert!(matches!(plain, Err(CheckError::Refused { .. })));
        assert!(fake.requests().is_empty());
    }

    #[tokio::test]
    async fn an_answer_without_a_token_is_not_yumdrakes() {
        let mut answer = me(Value::Null);
        answer.as_object_mut().unwrap().remove("token");
        assert_eq!(
            checked(200, answer).await,
            Err(CheckError::Refused {
                field: Field::Site,
                reason: "This address is not a Yumdrake server.".into(),
            })
        );
    }

    #[tokio::test]
    async fn a_refused_address_says_what_is_wrong_with_it() {
        let fake = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
        let https = "The server's address has to start with https://.";
        let unread = "The server's address cannot be read.";
        for (address, reason) in [
            ("http://yum.example.com", https),
            ("ftp://yum.example.com", https),
            ("https://yum example.com", unread),
            ("http://yum.example.com:port", unread),
            ("", unread),
        ] {
            let refused = yumdrake(&fake, address, &Token::new(TOKEN)).await;
            let expected = CheckError::Refused {
                field: Field::Site,
                reason: reason.into(),
            };
            assert_eq!(refused, Err(expected), "{address}");
        }
        assert!(fake.requests().is_empty());
    }

    #[test]
    fn a_403_of_yumdrake_refuses_the_connection() {
        let forbidden = IntakeError::Refused {
            service: "yumdrake",
            status: 403,
            reason: "you do not have permission to do this".into(),
        };
        assert_eq!(poll_failure("Yumdrake", &forbidden), PollFailure::Refused);
        let down = IntakeError::Unavailable {
            service: "yumdrake",
            reason: None,
        };
        assert_eq!(down.to_string(), "Yumdrake does not answer right now");
    }

    #[test]
    fn an_answer_that_is_not_yumdrakes_counts_as_out_of_reach() {
        for status in [302, 401, 403, 404] {
            let gateway = IntakeError::Status {
                service: "yumdrake",
                status,
            };
            assert_eq!(
                poll_failure("Yumdrake", &gateway),
                PollFailure::Unreachable(format!(
                    "Yumdrake cannot be reached: it answered HTTP {status}."
                )),
            );
        }
        let refused = IntakeError::Refused {
            service: "yumdrake",
            status: 401,
            reason: "sign in".into(),
        };
        assert_eq!(poll_failure("Yumdrake", &refused), PollFailure::Refused);
    }

    #[test]
    fn a_503_counts_as_a_service_that_cannot_be_reached_in_its_own_words() {
        let down = IntakeError::Unavailable {
            service: "jira",
            reason: None,
        };
        assert_eq!(
            poll_failure("Jira", &down),
            PollFailure::Unreachable("Jira does not answer right now".into())
        );
    }
}
