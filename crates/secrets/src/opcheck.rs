//! Whether 1Password accepts a service account token.

use crate::stores::op_command;
use crate::{Broker, Secret};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpCheckError {
    NotInstalled,
    Refused,
    /// With why, in Switchyard's own words.
    Unreachable(String),
}

/// What `op` says when 1Password, or `op` itself, does not accept the token (2.39.0 and 1Password's
/// answers). Anything else does not say that the token is wrong.
const REFUSALS: &[&str] = &[
    "decodesacredentials",
    "deserializeserviceaccount",
    "invalid service account token",
    "service account token is invalid",
    "signin credentials are not compatible",
    "service account deleted",
    "token has been revoked",
    "token has expired",
    "(401)",
    "401: unauthorized",
];

/// What `op` says when it could not talk to 1Password at all.
const NETWORK: &[&str] = &[
    "dial tcp",
    "no such host",
    "connection refused",
    "connection reset",
    "network is unreachable",
    "timeout",
    "timed out",
    "deadline exceeded",
    "tls",
];

fn unreachable(why: impl Into<String>) -> OpCheckError {
    OpCheckError::Unreachable(why.into())
}

impl Broker {
    /// How many vaults the token can see. `op`'s own words are never passed on: they can quote
    /// vault names.
    pub fn op_vault_count(
        &self,
        token: &Secret,
        timeout: std::time::Duration,
    ) -> Result<usize, OpCheckError> {
        let spec =
            op_command(&["vault", "list", "--format", "json"], token.clone()).with_timeout(timeout);
        let out = self.runner.run(&spec).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => OpCheckError::NotInstalled,
            std::io::ErrorKind::TimedOut => unreachable("it did not answer in time"),
            kind => unreachable(format!("op could not be run ({kind})")),
        })?;
        if !out.success() {
            let said = out.stderr.to_lowercase();
            let says = |phrases: &[&str]| phrases.iter().any(|p| said.contains(p));
            return Err(if says(REFUSALS) {
                OpCheckError::Refused
            } else if says(NETWORK) {
                unreachable("there is no connection to it")
            } else {
                let code = out.code.unwrap_or(-1);
                unreachable(format!("op failed with exit code {code}"))
            });
        }
        serde_json::from_str::<Vec<serde_json::Value>>(out.stdout.expose())
            .map(|vaults| vaults.len())
            .map_err(|_| unreachable("the answer of op was not understood"))
    }
}
