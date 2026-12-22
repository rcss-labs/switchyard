/// Errors never carry secret values or raw command output.
#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("SSO session expired; run `aws sso login`")]
    SsoExpired,
    #[error("`{program}` failed with exit code {code}{detail}")]
    Command {
        program: String,
        code: i32,
        /// Empty, or ": <truncated stderr>" for commands whose stderr is known not to hold secrets.
        detail: String,
    },
    #[error("could not run `{program}`: {reason}")]
    Spawn { program: String, reason: String },
    #[error("unexpected output from `{0}`")]
    Parse(&'static str),
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The secret store is locked, not running or unreachable (as opposed to "no such entry").
    #[error("secret store `{store}` unavailable{detail}")]
    StoreUnavailable { store: &'static str, detail: String },
    #[error("not configured: {0}")]
    NotConfigured(String),
    #[error("secret not found")]
    NotFound,
}
