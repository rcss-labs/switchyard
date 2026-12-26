//! The passwords and passphrases of servers, in the key store connector tokens use.

use crate::{Broker, Secret, SecretsError};

/// `SESSION.SERVER`; `None` unless both are letters, digits and `-`.
pub fn server_account(_session_id: &str, _server_id: &str) -> Option<String> {
    None
}

fn not_built() -> SecretsError {
    SecretsError::Unsupported("servers are not built yet".into())
}

impl Broker {
    pub fn server_secret(&self, _account: &str) -> Result<Option<Secret>, SecretsError> {
        Err(not_built())
    }

    pub fn set_server_secret(&self, _account: &str, _value: Secret) -> Result<(), SecretsError> {
        Err(not_built())
    }

    /// One that is not there is no error.
    pub fn delete_server_secret(&self, _account: &str) -> Result<(), SecretsError> {
        Err(not_built())
    }

    /// "Keychain", "KWallet" or "your keyring".
    pub fn secret_store_name(&self) -> &'static str {
        ""
    }
}
