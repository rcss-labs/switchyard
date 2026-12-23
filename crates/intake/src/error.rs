//! Error type shared by every intake module.

use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum IntakeError {
    /// Transport failure. The message never contains request headers.
    #[error("http transport error: {0}")]
    Transport(String),
    #[error("{service} returned HTTP {status}")]
    Status { service: &'static str, status: u16 },
    /// A refusal with the service's own reason.
    #[error("{service} returned HTTP {status}: {reason}")]
    Refused {
        service: &'static str,
        status: u16,
        reason: String,
    },
    #[error("{service} did not accept the email or the token. Check both in Settings, Sources.")]
    Login { service: &'static str },
    #[error("{} is limiting requests; try again in {}", name(.service), in_words(.retry_after))]
    RateLimited {
        service: &'static str,
        retry_after: Duration,
    },
    /// HTTP 503, with the service's own words when it gave some.
    #[error("{}", unavailable(.service, .reason.as_deref()))]
    Unavailable {
        service: &'static str,
        reason: Option<String>,
    },
    /// The vendor answered 200 but reported an API-level error (Slack `ok: false`).
    #[error("{service} API error: {message}")]
    Api {
        service: &'static str,
        message: String,
    },
    #[error("unexpected response from {service}: {message}")]
    BadResponse {
        service: &'static str,
        message: String,
    },
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    /// Not sent, or refused for a reason told in words.
    #[error("{0}")]
    Declined(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("command `{program}` failed: {message}")]
    Command { program: String, message: String },
}

/// The service as the owner knows it.
fn name(service: &str) -> &str {
    match service {
        "jira" => "Jira",
        "github" => "GitHub",
        "slack" => "Slack",
        other => other,
    }
}

fn unavailable(service: &str, reason: Option<&str>) -> String {
    match reason {
        Some(reason) => format!("{}: {reason}", name(service)),
        None => format!("{} does not answer right now", name(service)),
    }
}

/// A wait, rounded up to the unit it is said in.
fn in_words(wait: &Duration) -> String {
    let seconds = wait.as_secs();
    let (count, unit) = match seconds {
        0 => return "a moment".into(),
        1..=59 => (seconds, "second"),
        60..=3599 => (seconds.div_ceil(60), "minute"),
        _ => (seconds.div_ceil(3600), "hour"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}
