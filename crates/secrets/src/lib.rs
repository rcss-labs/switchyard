//! Secrets broker: AWS role credentials via the `aws` CLI, a git credential
//! helper, secret-store lookups and connector tokens.
//!
//! Rules: secret values never appear in argv, `Debug` output, errors or logs.
//! Secrets travel through stdin/stdout of child processes only.

mod aws;
mod broker;
mod error;
mod git;
mod runner;
mod secret;
mod stores;

pub use aws::{aws_config_file, AwsProcessCredentials, SsoStatus};
pub use broker::{Broker, GitHostGrant, Platform};
pub use error::SecretsError;
pub use runner::{CommandOutput, CommandRunner, CommandSpec, SystemRunner};
pub use secret::Secret;
