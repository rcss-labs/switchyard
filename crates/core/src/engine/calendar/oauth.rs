//! PKCE, `state`, the address of the sign-in and the two token requests. Nothing here asks
//! anything: the requests are made and the answers read by whoever sends them.

use crate::config::GoogleAddresses;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ring::rand::SecureRandom;
use serde_json::Value;
use switchyard_intake::http::{HttpRequest, Method};
use switchyard_secrets::Secret;

/// Read only, by Google's own scopes: the events, and the list of calendars.
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) const SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/calendar.events.readonly",
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
];

/// The proof that the code is exchanged by whoever asked for it (RFC 7636, S256).
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) struct Pkce {
    pub(super) verifier: Secret,
    pub(super) challenge: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pkce")
            .field("challenge", &self.challenge)
            .finish_non_exhaustive()
    }
}

// Used by Task 3, which removes this.
#[allow(dead_code)]
impl Pkce {
    pub(super) fn new() -> Self {
        let verifier = random();
        let challenge = challenge_of(&verifier);
        Self {
            verifier: Secret::new(verifier),
            challenge,
        }
    }
}

// Used by Task 3, which removes this.
#[allow(dead_code)]
fn challenge_of(verifier: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hash)
}

/// 32 random bytes, base64url without padding.
// Used by Task 3, which removes this.
#[allow(dead_code)]
fn random() -> String {
    let mut bytes = [0; 32];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system has randomness");
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What the callback has to bring back.
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) fn new_state() -> String {
    random()
}

/// The page the owner agrees on. `prompt=consent`: a new refresh token also for an account that
/// is added again.
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) fn auth_url(
    addresses: &GoogleAddresses,
    client_id: &str,
    redirect: &str,
    challenge: &str,
    state: &str,
) -> String {
    let scopes = SCOPES.join(" ");
    let params = [
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", &scopes),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("prompt", "consent"),
    ];
    reqwest::Url::parse_with_params(&addresses.auth, params)
        .expect("Google's address is one")
        .into()
}

/// A form to the token address; the secret only when there is one.
fn token_request(
    addresses: &GoogleAddresses,
    client_id: &str,
    secret: Option<&Secret>,
    fields: &[(&str, &str)],
) -> HttpRequest {
    // Only to write the form as a query is written.
    let mut form = reqwest::Url::parse("http://form.invalid/").expect("an address");
    {
        let mut pairs = form.query_pairs_mut();
        pairs.append_pair("client_id", client_id);
        if let Some(secret) = secret.filter(|s| !s.is_empty()) {
            pairs.append_pair("client_secret", secret.expose());
        }
        pairs.extend_pairs(fields);
    }
    HttpRequest {
        method: Method::Post,
        url: addresses.token.clone(),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(form.query().unwrap_or_default().as_bytes().to_vec()),
        keep_tail: None,
    }
}

/// The code of a sign-in for its tokens.
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) fn exchange_request(
    addresses: &GoogleAddresses,
    client_id: &str,
    secret: Option<&Secret>,
    code: &Secret,
    verifier: &Secret,
    redirect: &str,
) -> HttpRequest {
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", code.expose()),
        ("code_verifier", verifier.expose()),
        ("redirect_uri", redirect),
    ];
    token_request(addresses, client_id, secret, &fields)
}

/// A new access token for a stored login.
pub(super) fn refresh_request(
    addresses: &GoogleAddresses,
    client_id: &str,
    secret: Option<&Secret>,
    refresh: &Secret,
) -> HttpRequest {
    let fields = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.expose()),
    ];
    token_request(addresses, client_id, secret, &fields)
}

#[derive(Debug)]
pub(super) struct Tokens {
    pub(super) access: Secret,
    /// In seconds.
    pub(super) expires_in: u64,
    /// Only of an exchanged code.
    // Read by Task 3, which removes this.
    #[allow(dead_code)]
    pub(super) refresh: Option<Secret>,
    /// What the owner agreed to.
    // Read by Task 3, which removes this.
    #[allow(dead_code)]
    pub(super) scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TokenError {
    /// The code or the login is not taken any more.
    Ended,
    /// Google does not take the request of this client: its ID, its secret or its kind.
    BadClient,
    /// An administrator does not allow the app. Google's own words, not yet fit to be shown:
    /// see [`sentence`].
    Blocked(String),
    /// Worth another try; 429 also stands for a usage limit.
    Other(u16),
}

/// What the token address answered. Of a refusal only an administrator's sentence is kept.
pub(super) fn token_answer(status: u16, body: &[u8]) -> Result<Tokens, TokenError> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let text = |name: &str| body[name].as_str().unwrap_or_default();
    // A string from the token address; an object from Google's API in front of it.
    let error = text("error");
    let says = text("error_description");
    if error == "invalid_grant" {
        return Err(TokenError::Ended);
    }
    let of_admin = {
        let says = says.to_ascii_lowercase();
        says.contains("admin") || says.contains("policy")
    };
    if error == "admin_policy_enforced" || (error == "access_denied" && of_admin) {
        return Err(TokenError::Blocked(says.to_string()));
    }
    let all = body["error"].to_string().to_ascii_lowercase();
    let limited = ["usagelimits", "ratelimitexceeded", "rate_limit_exceeded"]
        .iter()
        .any(|limit| all.contains(limit));
    if status == 429 || (status == 403 && limited) {
        return Err(TokenError::Other(429));
    }
    if matches!(error, "invalid_client" | "unauthorized_client")
        || matches!(status, 400 | 401 | 403)
    {
        return Err(TokenError::BadClient);
    }
    let access = text("access_token");
    if !(200..300).contains(&status) || access.is_empty() {
        return Err(TokenError::Other(status));
    }
    Ok(Tokens {
        access: Secret::new(access.to_string()),
        expires_in: body["expires_in"].as_u64().unwrap_or_default(),
        refresh: body["refresh_token"]
            .as_str()
            .map(|token| Secret::new(token.to_string())),
        scopes: text("scope")
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    })
}

/// Google's words about a block, to be shown: without anything that was sent to Google, plain
/// and short.
pub(super) fn sentence(said: &str, sent: &[&Secret]) -> String {
    let mut said = said.to_string();
    for secret in sent.iter().filter(|s| !s.is_empty()) {
        // As it is, and as a form writes it.
        let mut form = reqwest::Url::parse("http://form.invalid/").expect("an address");
        form.query_pairs_mut().append_pair("", secret.expose());
        let encoded = form.query().and_then(|q| q.strip_prefix('='));
        for text in [Some(secret.expose()), encoded].into_iter().flatten() {
            said = said.replace(text, "…");
        }
    }
    let plain = said.replace(char::is_control, " ");
    let short: String = plain.trim().chars().take(200).collect();
    match short.is_empty() {
        true => "Google blocks this app.".into(),
        false => short,
    }
}

/// The owner may untick a permission; without both nothing is saved.
// Used by Task 3, which removes this.
#[allow(dead_code)]
pub(super) fn has_both_scopes(scopes: &[String]) -> bool {
    SCOPES
        .iter()
        .all(|needed| scopes.iter().any(|granted| granted == needed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const REDIRECT: &str = "http://127.0.0.1:41001/callback";

    fn query(url: &str) -> BTreeMap<String, String> {
        let url = reqwest::Url::parse(url).unwrap();
        url.query_pairs().into_owned().collect()
    }

    fn form(request: &HttpRequest) -> BTreeMap<String, String> {
        let body = String::from_utf8(request.body.clone().unwrap()).unwrap();
        query(&format!("http://form.invalid/?{body}"))
    }

    fn secret(value: &str) -> Secret {
        Secret::new(value.into())
    }

    #[test]
    fn the_sign_in_address_has_pkce_state_both_scopes_and_consent() {
        let pkce = Pkce::new();
        let url = auth_url(
            &GoogleAddresses::default(),
            "1-a b.apps.googleusercontent.com",
            REDIRECT,
            &pkce.challenge,
            "the-state",
        );
        assert!(
            url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"),
            "{url}"
        );
        assert!(!url.contains(pkce.verifier.expose()), "{url}");
        let asked = query(&url);
        let expected = [
            ("client_id", "1-a b.apps.googleusercontent.com"),
            ("redirect_uri", REDIRECT),
            ("response_type", "code"),
            (
                "scope",
                "https://www.googleapis.com/auth/calendar.events.readonly \
                 https://www.googleapis.com/auth/calendar.calendarlist.readonly",
            ),
            ("code_challenge", pkce.challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", "the-state"),
            ("prompt", "consent"),
        ];
        let expected: BTreeMap<String, String> = expected
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(asked, expected);
    }

    #[test]
    fn two_states_are_never_the_same() {
        let plain = |text: &str| {
            // 32 bytes, base64url without padding.
            text.len() == 43
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        let (a, b) = (new_state(), new_state());
        assert_ne!(a, b);
        assert!(plain(&a) && plain(&b), "{a} {b}");
        let (a, b) = (Pkce::new(), Pkce::new());
        assert_ne!(a.verifier.expose(), b.verifier.expose());
        assert!(plain(a.verifier.expose()) && plain(&a.challenge));
        assert_eq!(a.challenge, challenge_of(a.verifier.expose()));
        assert!(!format!("{a:?}").contains(a.verifier.expose()));
    }

    #[test]
    fn the_challenge_is_that_of_the_standard() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn the_token_requests_are_forms_and_their_debug_shows_nothing() {
        let addresses = GoogleAddresses::default();
        let exchange = exchange_request(
            &addresses,
            "id",
            Some(&secret("s&cret=1")),
            &secret("the/code+1"),
            &secret("the-verifier"),
            REDIRECT,
        );
        let refresh = refresh_request(&addresses, "id", None, &secret("1//refresh"));
        for request in [&exchange, &refresh] {
            assert_eq!(request.method, Method::Post);
            assert_eq!(request.url, "https://oauth2.googleapis.com/token");
            assert_eq!(
                request.header_value("content-type"),
                Some("application/x-www-form-urlencoded")
            );
            let shown = format!("{request:?}");
            assert!(
                !shown.contains("cret") && !shown.contains("refresh-") && !shown.contains("code+")
            );
        }
        let sent = form(&exchange);
        assert_eq!(sent["grant_type"], "authorization_code");
        assert_eq!(sent["client_id"], "id");
        assert_eq!(sent["client_secret"], "s&cret=1");
        assert_eq!(sent["code"], "the/code+1");
        assert_eq!(sent["code_verifier"], "the-verifier");
        assert_eq!(sent["redirect_uri"], REDIRECT);
        let sent = form(&refresh);
        assert_eq!(sent["grant_type"], "refresh_token");
        assert_eq!(sent["refresh_token"], "1//refresh");
        assert!(!sent.contains_key("client_secret"));
        let empty = refresh_request(&addresses, "id", Some(&secret("")), &secret("r"));
        assert!(!form(&empty).contains_key("client_secret"));
    }

    #[test]
    fn a_token_answer_is_read_or_told_apart() {
        let body = serde_json::json!({
            "access_token": "access-marker",
            "expires_in": 3599,
            "refresh_token": "refresh-marker",
            "scope": "a b",
        })
        .to_string();
        let tokens = token_answer(200, body.as_bytes()).unwrap();
        assert_eq!(tokens.access.expose(), "access-marker");
        assert_eq!(tokens.expires_in, 3599);
        assert_eq!(tokens.refresh.as_ref().unwrap().expose(), "refresh-marker");
        assert_eq!(tokens.scopes, ["a", "b"]);
        let shown = format!("{tokens:?}");
        assert!(!shown.contains("marker"), "{shown}");

        let error = |status, name: &str| {
            let body = serde_json::json!({"error": name}).to_string();
            token_answer(status, body.as_bytes()).err()
        };
        assert_eq!(error(400, "invalid_grant"), Some(TokenError::Ended));
        assert_eq!(error(401, "invalid_client"), Some(TokenError::BadClient));
        assert_eq!(
            error(400, "unauthorized_client"),
            Some(TokenError::BadClient)
        );
        assert_eq!(error(429, "slow_down"), Some(TokenError::Other(429)));
        assert_eq!(
            token_answer(502, b"<html>").err(),
            Some(TokenError::Other(502))
        );
        // A success without a token is none.
        assert_eq!(token_answer(200, b"{}").err(), Some(TokenError::Other(200)));
    }

    #[test]
    fn a_refusal_of_the_token_address_is_told_apart() {
        let answer = |status, body: serde_json::Value| {
            token_answer(status, body.to_string().as_bytes()).err()
        };
        let error = |status, name: &str| answer(status, serde_json::json!({"error": name}));
        // A request that Google will never take is the client's fault.
        for (status, name) in [
            (400, "unsupported_grant_type"),
            (400, "invalid_request"),
            (401, ""),
            (403, "access_denied"),
        ] {
            assert_eq!(error(status, name), Some(TokenError::BadClient), "{name}");
        }
        // Too many requests and a broken Google pass.
        assert_eq!(
            error(403, "rate_limit_exceeded"),
            Some(TokenError::Other(429))
        );
        let limit = serde_json::json!({"error": {"errors": [{"domain": "usageLimits"}]}});
        assert_eq!(answer(403, limit), Some(TokenError::Other(429)));
        assert_eq!(error(500, "internal_failure"), Some(TokenError::Other(500)));
        for (status, name, says) in [
            (400, "admin_policy_enforced", "Blocked."),
            (
                403,
                "access_denied",
                "Your administrator does not allow it.",
            ),
        ] {
            let body = serde_json::json!({"error": name, "error_description": says});
            assert_eq!(answer(status, body), Some(TokenError::Blocked(says.into())));
        }
    }

    #[test]
    fn googles_sentence_is_short_plain_and_without_what_was_sent() {
        let (token, key) = (secret("1//a+b"), secret("GOCSPX-marker"));
        let said = "No.\n refresh_token=1//a+b form=1%2F%2Fa%2Bb key=GOCSPX-marker";
        let shown = sentence(said, &[&token, &key]);
        assert_eq!(shown, "No.  refresh_token=… form=… key=…");
        // Cut after the secrets are gone, so that no part of one is left.
        let long = format!("{}GOCSPX-marker", "x".repeat(195));
        let shown = sentence(&long, &[&key]);
        assert_eq!(shown.chars().count(), 196);
        assert!(!shown.contains("GOC"), "{shown}");
        assert_eq!(sentence("  ", &[]), "Google blocks this app.");
    }

    #[test]
    fn both_permissions_are_needed() {
        let granted = |scopes: &[&str]| {
            has_both_scopes(&scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        let [events, list] = SCOPES;
        assert!(granted(&[list, "openid", events]));
        assert!(!granted(&[events]));
        assert!(!granted(&[list]));
        assert!(!granted(&[]));
    }
}
