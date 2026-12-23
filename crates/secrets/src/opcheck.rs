//! Whether 1Password accepts a service account token.

use crate::stores::op_command;
use crate::{Broker, Secret};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCheckError {
    NotInstalled,
    Refused,
    Unreachable,
}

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

impl Broker {
    /// How many vaults the token can see. `op`'s own words are never passed on: they can quote
    /// vault names.
    pub fn op_vault_count(
        &self,
        token: &Secret,
        timeout: std::time::Duration,
    ) -> Result<usize, OpCheckError> {
        let spec = op_command(&["vault", "list", "--format", "json"], token.clone())
            .with_timeout(timeout);
        let out = self.runner.run(&spec).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => OpCheckError::NotInstalled,
            _ => OpCheckError::Unreachable,
        })?;
        if !out.success() {
            let said = out.stderr.to_lowercase();
            return Err(match NETWORK.iter().any(|n| said.contains(n)) {
                true => OpCheckError::Unreachable,
                false => OpCheckError::Refused,
            });
        }
        serde_json::from_str::<Vec<serde_json::Value>>(out.stdout.expose())
            .map(|vaults| vaults.len())
            .map_err(|_| OpCheckError::Unreachable)
    }
}
