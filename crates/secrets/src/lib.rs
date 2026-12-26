//! Secrets broker: AWS role credentials via the `aws` CLI, a git credential
//! helper, secret stores (AWS Secrets Manager among them) and connector tokens.
//!
//! Rules: secret values never appear in argv, `Debug` output, errors or logs.
//! Secrets travel through stdin/stdout of child processes only.

mod asm;
mod aws;
mod aws_profiles;
mod broker;
mod calendar;
mod error;
mod git;
mod keychain;
mod opcheck;
mod runner;
mod secret;
mod servers;
mod stores;

pub use aws::{aws_config_file, AwsProcessCredentials, SsoStatus};
pub use aws_profiles::{sso_profiles, AwsCli, AwsError, SsoLogin, SsoProfile};
pub use broker::{Broker, GitHostGrant, Platform};
pub use calendar::{calendar_key, CALENDAR_CLIENT_KEY};
pub use error::SecretsError;
pub use keychain::{KeychainBackend, KeychainError, SystemKeychain, UnavailableKeychain};
pub use opcheck::OpCheckError;
pub use runner::{CommandOutput, CommandRunner, CommandSpec, SystemRunner};
pub use secret::Secret;
pub use servers::server_account;
