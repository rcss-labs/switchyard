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
    #[error("rate limited by {service}; retry after {retry_after:?}")]
    RateLimited {
        service: &'static str,
        retry_after: Duration,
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
