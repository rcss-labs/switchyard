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
        IntakeError::Status { status: 401, .. } | IntakeError::Refused { status: 401, .. } => {
            PollFailure::Refused
        }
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
fn scrubbed(text: &str, token: &Token) -> String {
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
