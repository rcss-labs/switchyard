//! macOS Keychain access, in process.
//!
//! Items are created by the Core process itself (not through `/usr/bin/security`), so
//! the item's access list trusts Core only and any other program running as the owner
//! triggers a macOS prompt.
//!
//! Keychain calls can block on a user prompt. Callers must run them under
//! `tokio::task::spawn_blocking` with a timeout. A prompt that is denied or cancelled
//! surfaces as `StoreUnavailable`, never "not found". Core's code signature changes
//! between ad-hoc builds, so macOS may ask again after an upgrade.

use crate::Secret;

/// A failed keychain operation (denied, cancelled, locked, missing keychain, ...).
/// The message never contains secret values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeychainError(pub String);

/// Generic-password access, behind a trait so tests never touch a real keychain.
pub trait KeychainBackend: Send + Sync {
    /// `Ok(None)` only when the item does not exist.
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError>;
    /// Creates the item, or updates its value if it exists.
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError>;
}

/// Used where there is no macOS Keychain (Linux builds).
pub struct UnavailableKeychain;

impl KeychainBackend for UnavailableKeychain {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
    fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
}

#[cfg(target_os = "macos")]
pub use macos::SystemKeychain;

#[cfg(target_os = "macos")]
mod macos {
    use super::{KeychainBackend, KeychainError};
    use crate::Secret;
    use security_framework::os::macos::keychain::SecKeychain;
    use std::path::PathBuf;

    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    const ERR_SEC_USER_CANCELED: i32 = -128;
    const ERR_SEC_AUTH_FAILED: i32 = -25293;
    const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;
    const ERR_SEC_NO_DEFAULT_KEYCHAIN: i32 = -25307;

    /// The user's default keychain, or an explicit keychain file (used by the opt-in
    /// integration test with a temporary keychain).
    #[derive(Default)]
    pub struct SystemKeychain {
        path: Option<PathBuf>,
    }

    impl SystemKeychain {
        pub fn default_keychain() -> Self {
            SystemKeychain { path: None }
        }
        pub fn at_path(path: impl Into<PathBuf>) -> Self {
            SystemKeychain {
                path: Some(path.into()),
            }
        }
        fn keychain(&self) -> Result<SecKeychain, security_framework::base::Error> {
            match &self.path {
                Some(p) => SecKeychain::open(p),
                None => SecKeychain::default(),
            }
        }
    }

    fn describe(e: &security_framework::base::Error) -> KeychainError {
        let hint = match e.code() {
            ERR_SEC_USER_CANCELED => "the keychain prompt was cancelled",
            ERR_SEC_AUTH_FAILED => "keychain access was denied",
            ERR_SEC_INTERACTION_NOT_ALLOWED => "the keychain is locked and cannot prompt",
            ERR_SEC_NO_DEFAULT_KEYCHAIN => "no default keychain",
            _ => "keychain error",
        };
        KeychainError(format!("{hint} (code {})", e.code()))
    }

    impl KeychainBackend for SystemKeychain {
        fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
            let keychain = self.keychain().map_err(|e| describe(&e))?;
            match keychain.find_generic_password(service, account) {
                Ok((password, _item)) => {
                    let text = String::from_utf8(password.to_vec())
                        .map_err(|_| KeychainError("stored value is not UTF-8".into()))?;
                    Ok(Some(Secret::new(text)))
                }
                Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
                Err(e) => Err(describe(&e)),
            }
        }

        fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
            let keychain = self.keychain().map_err(|e| describe(&e))?;
            keychain
                .set_generic_password(service, account, value.expose().as_bytes())
                .map_err(|e| describe(&e))
        }
    }
}
