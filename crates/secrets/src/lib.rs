//! Secrets broker: AWS role credentials via the `aws` CLI, a git credential
//! helper, secret stores (AWS Secrets Manager among them) and connector tokens.
//!
//! Rules: secret values never appear in argv, `Debug` output, errors or logs.
//! Secrets travel through stdin/stdout of child processes only.

mod asm;
mod aws;
mod broker;
mod error;
mod git;
mod keychain;
mod runner;
mod secret;
mod stores;

pub use aws::{aws_config_file, AwsProcessCredentials, SsoStatus};
pub use broker::{Broker, GitHostGrant, Platform};
pub use error::SecretsError;
#[cfg(target_os = "macos")]
pub use keychain::SystemKeychain;
pub use keychain::{KeychainBackend, KeychainError, UnavailableKeychain};
pub use runner::{CommandOutput, CommandRunner, CommandSpec, SystemRunner};
pub use secret::Secret;
