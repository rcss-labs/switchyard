//! The AWS login of RDS: a token of an SSO profile as the password.

use super::Secret;
use switchyard_proto::AwsLogin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwsFailed {
    NoProgram,
    /// The profile is no plain SSO profile.
    NotSso,
    /// The SSO login has expired or is missing.
    Expired,
    Failed,
}

/// The token of `aws rds generate-db-auth-token`.
pub fn token(
    _login: &AwsLogin,
    _address: &str,
    _port: u16,
    _user: &str,
) -> Result<Secret, AwsFailed> {
    // Not built.
    Err(AwsFailed::Failed)
}
