//! Minimal injectable HTTP layer. Tokens live only in request headers, and
//! `Debug` output never prints header values.

use crate::error::IntakeError;
use async_trait::async_trait;
use std::fmt;
use std::io::Write;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
}

#[derive(Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Keep only this many bytes from the end of the answer, for a log of any size.
    pub keep_tail: Option<usize>,
}

impl HttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            keep_tail: None,
        }
    }

    pub fn post_json(url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self::json(Method::Post, url, body)
    }

    pub fn json(method: Method, url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self {
            method,
            url: url.into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(body.to_string().into_bytes()),
            keep_tail: None,
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }

    pub fn body_json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(self.body.as_deref()?).ok()
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("header_names", &names)
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn json(status: u16, body: &serde_json::Value) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }

    pub fn parse_json(&self, service: &'static str) -> Result<serde_json::Value, IntakeError> {
        serde_json::from_slice(&self.body).map_err(|e| IntakeError::BadResponse {
            service,
            message: format!("invalid JSON: {e}"),
        })
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn percent_encode(text: &str) -> String {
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

#[async_trait]
pub trait HttpClient: Send + Sync {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError>;

    /// Like `send`, but the body of a success goes to `to`, at most `max` bytes, and is not in
    /// the answer.
    async fn download(
        &self,
        request: HttpRequest,
        to: &mut (dyn Write + Send),
        max: u64,
    ) -> Result<HttpResponse, IntakeError> {
        let mut response = self.send(request).await?;
        if (200..300).contains(&response.status) {
            take(to, &response.body, &mut 0, max)?;
            response.body.clear();
        }
        Ok(response)
    }
}

/// Writes a part of a download, unless it would be more than `max` bytes in all.
fn take(
    to: &mut (dyn Write + Send),
    part: &[u8],
    written: &mut u64,
    max: u64,
) -> Result<(), IntakeError> {
    *written += part.len() as u64;
    if *written > max {
        return Err(IntakeError::Declined(
            "the file is larger than Switchyard takes".into(),
        ));
    }
    Ok(to.write_all(part)?)
}

/// Production client on reqwest with rustls.
pub struct ReqwestClient {
    inner: reqwest::Client,
}

impl ReqwestClient {
    pub fn new() -> Result<Self, IntakeError> {
        let inner = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("switchyard-intake")
            .redirect(same_origin())
            .build()
            .map_err(|e| IntakeError::Transport(e.without_url().to_string()))?;
        Ok(Self { inner })
    }
}

/// A request carries a token, which goes to the host it was sent to and no other. A redirect
/// elsewhere is not followed: its answer is returned as it is.
fn same_origin() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let origin = |u: &reqwest::Url| {
            (
                u.scheme().to_string(),
                u.host_str().map(str::to_string),
                u.port_or_known_default(),
            )
        };
        let first = attempt.previous().first().map(origin);
        if attempt.previous().len() < 10 && first == Some(origin(attempt.url())) {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

impl ReqwestClient {
    fn builder(&self, request: HttpRequest) -> reqwest::RequestBuilder {
        let mut builder = match request.method {
            Method::Get => self.inner.get(&request.url),
            Method::Post => self.inner.post(&request.url),
            Method::Put => self.inner.put(&request.url),
            Method::Patch => self.inner.patch(&request.url),
        };
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        builder
    }
}

#[async_trait]
impl HttpClient for ReqwestClient {
    async fn download(
        &self,
        request: HttpRequest,
        to: &mut (dyn Write + Send),
        max: u64,
    ) -> Result<HttpResponse, IntakeError> {
        let failed = |e: reqwest::Error| IntakeError::Transport(e.without_url().to_string());
        // An archive takes longer than any answer.
        let builder = self.builder(request).timeout(Duration::from_secs(3600));
        let mut response = builder.send().await.map_err(failed)?;
        let mut answer = HttpResponse {
            status: response.status().as_u16(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        if !response.status().is_success() {
            answer.body = read_body(response, Some(64 * 1024)).await?;
            return Ok(answer);
        }
        let mut written = 0;
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            take(to, &chunk, &mut written, max)?;
        }
        Ok(answer)
    }

    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        let keep_tail = request.keep_tail;
        let mut builder = self.builder(request);
        if keep_tail.is_some() {
            // A log of hundreds of megabytes takes longer than any other answer.
            builder = builder.timeout(Duration::from_secs(600));
        }
        let response = builder
            .send()
            .await
            .map_err(|e| IntakeError::Transport(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(n, v)| Some((n.to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let body = read_body(response, keep_tail).await?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

async fn read_body(
    mut response: reqwest::Response,
    keep_tail: Option<usize>,
) -> Result<Vec<u8>, IntakeError> {
    let failed = |e: reqwest::Error| IntakeError::Transport(e.without_url().to_string());
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        body.extend_from_slice(&chunk);
        // Twice the size before it is cut, so that the bytes are not moved for every chunk.
        if let Some(keep) = keep_tail.filter(|keep| body.len() > keep.saturating_mul(2)) {
            body.drain(..body.len() - keep);
        }
    }
    if let Some(keep) = keep_tail.filter(|keep| body.len() > *keep) {
        body.drain(..body.len() - keep);
    }
    Ok(body)
}

#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub max_retries: u32,
    /// Longest `Retry-After` the poller is willing to sleep through.
    pub max_wait: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            max_wait: Duration::from_secs(60),
        }
    }
}

/// The longest a write waits in all for a service that asks for time.
const WRITE_WAIT: Duration = Duration::from_secs(5);

/// Sends a request that only reads, honouring `Retry-After` on 429 and 503. Any other non-2xx
/// answer becomes `IntakeError::Status`.
pub async fn send_checked(
    client: &dyn HttpClient,
    service: &'static str,
    request: HttpRequest,
    policy: &RetryPolicy,
) -> Result<HttpResponse, IntakeError> {
    send(client, service, request, policy, false).await
}

/// Sends a request that changes something, once. It is repeated only after a 429 that names a
/// time to wait, which says that nothing was done; after a timeout or a 5xx nobody knows.
pub async fn send_write(
    client: &dyn HttpClient,
    service: &'static str,
    request: HttpRequest,
    policy: &RetryPolicy,
) -> Result<HttpResponse, IntakeError> {
    send(client, service, request, policy, true).await
}

async fn send(
    client: &dyn HttpClient,
    service: &'static str,
    request: HttpRequest,
    policy: &RetryPolicy,
    write: bool,
) -> Result<HttpResponse, IntakeError> {
    let mut attempt = 0;
    let mut waited = Duration::ZERO;
    loop {
        let response = client.send(request.clone()).await?;
        // 304 answers only a request that says what it has already.
        if (200..300).contains(&response.status) || response.status == 304 {
            return Ok(response);
        }
        let repeatable = match write {
            // Whoever clicked is waiting; a change that arrives minutes later surprises.
            true => response.status == 429 && response.header("retry-after").is_some(),
            false => response.status == 429 || response.status == 503,
        };
        // A 503 to a write stays what it is: it says nothing about what was done.
        if response.status == 429 || (response.status == 503 && !write) {
            let retry_after = wait_of(&response, Duration::from_secs(1));
            let too_long = write && waited + retry_after > WRITE_WAIT;
            if repeatable
                && !too_long
                && attempt < policy.max_retries
                && retry_after <= policy.max_wait
            {
                attempt += 1;
                waited += retry_after;
                tokio::time::sleep(retry_after).await;
                continue;
            }
            return Err(match response.status {
                503 => IntakeError::Unavailable {
                    service,
                    reason: reason(&response),
                },
                _ => IntakeError::RateLimited {
                    service,
                    retry_after,
                },
            });
        }
        return Err(refusal(service, &response));
    }
}

/// What an answer that is not a success says.
pub(crate) fn refusal(service: &'static str, response: &HttpResponse) -> IntakeError {
    let status = response.status;
    if status == 429 || (status == 403 && is_rate_limit(response)) {
        return IntakeError::RateLimited {
            service,
            retry_after: wait_of(response, Duration::from_secs(60)),
        };
    }
    match reason(response) {
        Some(reason) => IntakeError::Refused {
            service,
            status,
            reason,
        },
        None => IntakeError::Status { service, status },
    }
}

/// How long to wait: `Retry-After`, else until the reset of a spent rate limit, else `otherwise`.
pub(crate) fn wait_of(response: &HttpResponse, otherwise: Duration) -> Duration {
    let number = |name: &str| response.header(name)?.trim().parse::<u64>().ok();
    if let Some(seconds) = number("retry-after") {
        return Duration::from_secs(seconds);
    }
    let reset = number("x-ratelimit-reset").filter(|_| number("x-ratelimit-remaining") == Some(0));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match reset {
        Some(reset) => Duration::from_secs(reset.saturating_sub(now)),
        None => otherwise,
    }
}

/// GitHub refuses too many requests with 403 as well as with 429.
fn is_rate_limit(response: &HttpResponse) -> bool {
    response.header("retry-after").is_some()
        || response.header("x-ratelimit-remaining") == Some("0")
        || String::from_utf8_lossy(&response.body)
            .to_ascii_lowercase()
            .contains("rate limit")
}

const LONGEST_REASON: usize = 300;

/// What the service says about its refusal, as one line: `errorMessages` and `errors` of Jira,
/// `message` and `errors` of GitHub, `error.message` of Yumdrake.
fn reason(response: &HttpResponse) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(&response.body).ok()?;
    let messages = body["errorMessages"].as_array().into_iter().flatten();
    let by_field = body["errors"].as_object().into_iter().flatten();
    let listed = body["errors"].as_array().into_iter().flatten();
    let text: Vec<&str> = messages
        .chain(by_field.map(|(_, message)| message))
        .filter_map(|m| m.as_str())
        .chain(body["message"].as_str())
        .chain(body["error"]["message"].as_str())
        .chain(listed.filter_map(|e| e["message"].as_str().or(e.as_str())))
        .collect();
    short_line(&text.join(" "))
}

fn short_line(text: &str) -> Option<String> {
    let line = text.replace(char::is_control, " ");
    let short: String = line.trim().chars().take(LONGEST_REASON).collect();
    (!short.is_empty()).then_some(short)
}

/// Scripted fake for tests in this crate and in crates that embed it.
pub struct FakeHttp {
    handler: Box<dyn Fn(&HttpRequest) -> HttpResponse + Send + Sync>,
    log: Mutex<Vec<HttpRequest>>,
}

impl FakeHttp {
    pub fn new(handler: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static) -> Self {
        Self {
            handler: Box::new(handler),
            log: Mutex::new(Vec::new()),
        }
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.log.lock().unwrap().clone()
    }
}

#[async_trait]
impl HttpClient for FakeHttp {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        let response = (self.handler)(&request);
        self.log.lock().unwrap().push(request);
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server on this computer that answers one request with `body`, in two chunks.
    fn serve(status: &'static str, body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            let _ = client.read(&mut [0; 4096]);
            let (a, b) = body.split_at(body.len() / 2);
            let _ = write!(
                client,
                "HTTP/1.1 {status}\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n\
                 {:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
                a.len(),
                b.len()
            );
        });
        url
    }

    #[tokio::test]
    async fn a_download_is_written_as_it_arrives_and_stops_at_its_limit() {
        let client = ReqwestClient::new().unwrap();
        let get = |url: String| HttpRequest::get(url);
        let mut file = Vec::new();
        let answer = client
            .download(get(serve("200 OK", "0123456789")), &mut file, 10)
            .await
            .unwrap();
        assert_eq!((answer.status, answer.body.len()), (200, 0));
        assert_eq!(file, b"0123456789");
        let mut file = Vec::new();
        let url = serve("200 OK", "0123456789");
        assert!(client.download(get(url), &mut file, 7).await.is_err());
        assert!(file.len() <= 7);
        // What a refusal says is in the answer, not in the file.
        let mut file = Vec::new();
        let url = serve("404 Not Found", "no such file");
        let answer = client.download(get(url), &mut file, 100).await.unwrap();
        assert_eq!((answer.status, file.len()), (404, 0));
        assert_eq!(answer.body, b"no such file");
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn retries_after_retry_after_header_then_succeeds() {
        let calls = Arc::new(AtomicU32::new(0));
        let seen = calls.clone();
        let fake = FakeHttp::new(move |_| {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                HttpResponse::json(429, &serde_json::json!({})).with_header("Retry-After", "0")
            } else {
                HttpResponse::json(200, &serde_json::json!({"ok": true}))
            }
        });
        let response = send_checked(
            &fake,
            "test",
            HttpRequest::get("https://x.test/"),
            &RetryPolicy::default(),
        )
        .await
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn gives_up_when_retry_after_exceeds_budget() {
        let fake = FakeHttp::new(|_| {
            HttpResponse::json(429, &serde_json::json!({})).with_header("retry-after", "3600")
        });
        let err = send_checked(
            &fake,
            "test",
            HttpRequest::get("https://x.test/"),
            &RetryPolicy::default(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, IntakeError::RateLimited { .. }));
        assert_eq!(fake.requests().len(), 1);
    }

    #[tokio::test]
    async fn stops_after_max_retries() {
        let fake = FakeHttp::new(|_| {
            HttpResponse::json(429, &serde_json::json!({})).with_header("Retry-After", "0")
        });
        let policy = RetryPolicy {
            max_retries: 2,
            ..RetryPolicy::default()
        };
        let err = send_checked(&fake, "test", HttpRequest::get("https://x.test/"), &policy)
            .await
            .unwrap_err();
        assert!(matches!(err, IntakeError::RateLimited { .. }));
        assert_eq!(fake.requests().len(), 3);
    }

    #[tokio::test]
    async fn a_403_for_too_many_requests_is_no_missing_permission() {
        let by_header = HttpResponse::json(403, &serde_json::json!({}))
            .with_header("x-ratelimit-remaining", "0");
        let by_words = HttpResponse::json(
            403,
            &serde_json::json!({"message": "You have exceeded a secondary rate limit."}),
        );
        for (answer, limited) in [
            (by_header, true),
            (by_words, true),
            (
                HttpResponse::json(403, &serde_json::json!({}))
                    .with_header("x-ratelimit-remaining", "4999"),
                false,
            ),
        ] {
            let fake = FakeHttp::new(move |_| answer.clone());
            let request = HttpRequest::get("https://x.test/");
            let error = send_checked(&fake, "test", request, &RetryPolicy::default())
                .await
                .unwrap_err();
            assert_eq!(
                matches!(error, IntakeError::RateLimited { .. }),
                limited,
                "{error}"
            );
        }
    }

    async fn written(status: u16, after: Option<&'static str>) -> (usize, IntakeError) {
        let fake = FakeHttp::new(move |_| {
            let answer = HttpResponse::json(status, &serde_json::json!({}));
            match after {
                Some(seconds) => answer.with_header("Retry-After", seconds),
                None => answer,
            }
        });
        let request = HttpRequest::post_json("https://x.test/", &serde_json::json!({}));
        let policy = RetryPolicy {
            max_retries: 2,
            ..RetryPolicy::default()
        };
        let error = send_write(&fake, "test", request, &policy)
            .await
            .unwrap_err();
        (fake.requests().len(), error)
    }

    #[tokio::test]
    async fn a_write_is_repeated_only_when_the_service_says_nothing_was_done() {
        assert_eq!(written(429, Some("0")).await.0, 3);
        assert_eq!(written(429, None).await.0, 1);
        for status in [500, 502, 503, 504] {
            let (sent, error) = written(status, Some("0")).await;
            assert_eq!(sent, 1, "{status}");
            assert!(
                matches!(error, IntakeError::Status { status: s, .. } if s == status),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn a_refusal_says_why_in_the_words_of_the_service() {
        for (body, words) in [
            (
                serde_json::json!({"errorMessages": [], "errors": {"assignee": "cannot be assigned"}}),
                "cannot be assigned",
            ),
            (
                serde_json::json!({"message": "Unprocessable Entity",
                    "errors": ["Can not approve your own pull request"]}),
                "Unprocessable Entity Can not approve your own pull request",
            ),
        ] {
            let fake = FakeHttp::new(move |_| HttpResponse::json(422, &body));
            let request = HttpRequest::get("https://x.test/");
            let error = send_write(&fake, "test", request, &RetryPolicy::default())
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("test returned HTTP 422: {words}")
            );
        }
    }

    #[test]
    fn debug_output_hides_header_values() {
        let request = HttpRequest::get("https://x.test/").header("Authorization", "Bearer s3cret");
        let printed = format!("{request:?}");
        assert!(!printed.contains("s3cret"));
        assert!(printed.contains("Authorization"));
    }

    async fn failure(
        status: u16,
        retry_after: &'static str,
        body: serde_json::Value,
    ) -> IntakeError {
        let fake = FakeHttp::new(move |_| {
            HttpResponse::json(status, &body).with_header("Retry-After", retry_after)
        });
        let request = HttpRequest::get("https://x.test/");
        send_checked(&fake, "jira", request, &RetryPolicy::default())
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn a_service_that_is_down_is_not_said_to_limit_requests() {
        let nothing = serde_json::json!({});
        assert_eq!(
            failure(503, "0", nothing.clone()).await.to_string(),
            "Jira does not answer right now"
        );
        for said in [
            serde_json::json!({"errorMessages": ["Down for maintenance."]}),
            serde_json::json!({"message": "Down for maintenance."}),
        ] {
            assert_eq!(
                failure(503, "0", said).await.to_string(),
                "Jira: Down for maintenance."
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn how_long_to_wait_is_said_in_words() {
        for (seconds, words) in [
            ("0", "a moment"),
            ("45", "45 seconds"),
            ("61", "2 minutes"),
            ("3600", "1 hour"),
            ("7201", "3 hours"),
        ] {
            let body = serde_json::json!({});
            assert_eq!(
                failure(429, seconds, body).await.to_string(),
                format!("Jira is limiting requests; try again in {words}")
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_waits_only_a_few_seconds_in_all() {
        let (sent, error) = written(429, Some("30")).await;
        assert_eq!(sent, 1);
        assert!(matches!(error, IntakeError::RateLimited { .. }), "{error}");
        // Twice three seconds would be more than a write may wait.
        assert_eq!(written(429, Some("3")).await.0, 2);
    }
}
