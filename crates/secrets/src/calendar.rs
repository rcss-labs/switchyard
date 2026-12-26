//! The logins of the owner's Google calendars, in the key store connector tokens use.

use crate::{Broker, Secret, SecretsError};
use sha2::{Digest, Sha256};

/// The service of connector tokens, so no store has to know a new one.
const SERVICE: &str = "switchyard-connector";

/// The entry of the OAuth client's secret.
pub const CALENDAR_CLIENT_KEY: &str = "calendar.client";

/// The entry of one account's refresh token. A hash, so that no key store has to bear an `@`.
pub fn calendar_key(account: &str) -> String {
    let hash = Sha256::digest(account.to_lowercase().as_bytes());
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("calendar.{hex}")
}

impl Broker {
    pub fn calendar_secret(&self, key: &str) -> Result<Option<Secret>, SecretsError> {
        self.lookup(SERVICE, key)
    }

    pub fn set_calendar_secret(&self, key: &str, value: Secret) -> Result<(), SecretsError> {
        self.store_in(self.primary_store(), SERVICE, key, value)
    }

    /// One that is not there is no error.
    pub fn delete_calendar_secret(&self, key: &str) -> Result<(), SecretsError> {
        self.remove(SERVICE, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    };
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    const VALUE: &str = "REFRESHVALUE-7f3a";

    #[derive(Default)]
    struct FakeKeychain {
        items: Mutex<HashMap<(String, String), String>>,
    }

    impl KeychainBackend for FakeKeychain {
        fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
            let key = (service.to_string(), account.to_string());
            Ok(self
                .items
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .map(Secret::new))
        }

        fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
            Ok(self.get(service, account)?.is_some())
        }

        fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
            let key = (service.to_string(), account.to_string());
            let value = value.expose().to_string();
            self.items.lock().unwrap().insert(key, value);
            Ok(())
        }

        fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
            let key = (service.to_string(), account.to_string());
            self.items.lock().unwrap().remove(&key);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeCommands {
        calls: Mutex<Vec<CommandSpec>>,
        replies: Mutex<VecDeque<CommandOutput>>,
    }

    impl CommandRunner for FakeCommands {
        fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
            self.calls.lock().unwrap().push(spec.clone());
            Ok(self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("unscripted call"))
        }
    }

    fn rig(platform: Platform) -> (Arc<FakeCommands>, Arc<FakeKeychain>, Broker) {
        let commands = Arc::new(FakeCommands::default());
        let keychain = Arc::new(FakeKeychain::default());
        let broker = Broker::new(commands.clone())
            .with_keychain(keychain.clone())
            .with_platform(platform);
        (commands, keychain, broker)
    }

    #[test]
    fn a_calendar_key_has_no_sign_of_the_address() {
        let key = calendar_key("dana@example.com");
        let hex = key.strip_prefix("calendar.").unwrap();
        assert_eq!(hex.len(), 16);
        assert!(hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase()));
        assert!(!key.contains('@') && !key.contains("dana") && !key.contains("example"));
        assert_eq!(calendar_key("Dana@Example.com"), key);
        assert_ne!(calendar_key("dana@work.example"), key);
        assert_eq!(CALENDAR_CLIENT_KEY, "calendar.client");
    }

    #[test]
    fn a_token_is_stored_read_and_deleted() {
        let (_, keychain, broker) = rig(Platform::MacOs);
        let key = calendar_key("dana@example.com");
        assert!(broker.calendar_secret(&key).unwrap().is_none());
        broker
            .set_calendar_secret(&key, Secret::new(VALUE.into()))
            .unwrap();
        let read = broker.calendar_secret(&key).unwrap().unwrap();
        assert_eq!(read.expose(), VALUE);
        let stored = keychain.get("switchyard-connector", &key).unwrap().unwrap();
        assert_eq!(stored.expose(), VALUE);
        broker.delete_calendar_secret(&key).unwrap();
        assert!(broker.calendar_secret(&key).unwrap().is_none());
        // One that is not there is no error.
        broker.delete_calendar_secret(&key).unwrap();
    }

    #[test]
    fn the_value_goes_to_the_store_on_stdin_never_as_an_argument() {
        for platform in [Platform::KWallet, Platform::SecretService] {
            let (commands, _, broker) = rig(platform);
            commands.replies.lock().unwrap().push_back(CommandOutput {
                code: Some(0),
                stdout: Secret::new(String::new()),
                stderr: String::new(),
            });
            broker
                .set_calendar_secret(CALENDAR_CLIENT_KEY, Secret::new(VALUE.into()))
                .unwrap();
            let calls = commands.calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].stdin.as_ref().unwrap().expose(), VALUE);
            assert!(calls[0].args.iter().all(|a| !a.contains(VALUE)));
        }
    }
}
