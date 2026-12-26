//! The passwords and passphrases of servers, in the key store connector tokens use.

use crate::{Broker, Platform, Secret, SecretsError};

/// The service of server entries. Its own, so no name can reach a connector token or a credential.
pub(crate) const SERVER_SERVICE: &str = "switchyard-server";

/// `SESSION.SERVER.ENTRY`, `entry` new for every secret that is saved; `None` unless all three
/// are letters, digits and `-`.
pub fn server_account(session_id: &str, server_id: &str, entry: &str) -> Option<String> {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    [session_id, server_id, entry]
        .iter()
        .all(|part| plain(part))
        .then(|| format!("{session_id}.{server_id}.{entry}"))
}

impl Broker {
    pub fn server_secret(&self, account: &str) -> Result<Option<Secret>, SecretsError> {
        self.lookup(SERVER_SERVICE, account)
    }

    pub fn set_server_secret(&self, account: &str, value: Secret) -> Result<(), SecretsError> {
        self.store_in(self.primary_store(), SERVER_SERVICE, account, value)
    }

    /// One that is not there is no error.
    pub fn delete_server_secret(&self, account: &str) -> Result<(), SecretsError> {
        self.remove(SERVER_SERVICE, account)
    }

    /// "Keychain", "KWallet" or "your keyring".
    pub fn secret_store_name(&self) -> &'static str {
        match self.platform {
            Platform::MacOs => "Keychain",
            Platform::KWallet => "KWallet",
            Platform::SecretService => "your keyring",
        }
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

    const VALUE: &str = "SERVERVALUE-7f3a";

    #[derive(Default)]
    struct FakeKeychain {
        items: Mutex<HashMap<(String, String), String>>,
    }

    impl FakeKeychain {
        fn put(&self, service: &str, account: &str, value: &str) {
            let key = (service.to_string(), account.to_string());
            self.items.lock().unwrap().insert(key, value.to_string());
        }

        fn stored(&self, service: &str, account: &str) -> Option<String> {
            let key = (service.to_string(), account.to_string());
            self.items.lock().unwrap().get(&key).cloned()
        }
    }

    impl KeychainBackend for FakeKeychain {
        fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
            Ok(self.stored(service, account).map(Secret::new))
        }

        fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
            Ok(self.stored(service, account).is_some())
        }

        fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
            self.put(service, account, value.expose());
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

    impl FakeCommands {
        fn reply(&self, code: i32, stdout: &str, stderr: &str) {
            self.replies.lock().unwrap().push_back(CommandOutput {
                code: Some(code),
                stdout: Secret::new(stdout.to_string()),
                stderr: stderr.to_string(),
            });
        }

        fn calls(&self) -> Vec<CommandSpec> {
            self.calls.lock().unwrap().clone()
        }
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

    struct Rig {
        commands: Arc<FakeCommands>,
        keychain: Arc<FakeKeychain>,
        broker: Broker,
    }

    fn make_rig(platform: Platform) -> Rig {
        let commands = Arc::new(FakeCommands::default());
        let keychain = Arc::new(FakeKeychain::default());
        let broker = Broker::new(commands.clone())
            .with_keychain(keychain.clone())
            .with_platform(platform);
        Rig {
            commands,
            keychain,
            broker,
        }
    }

    #[test]
    fn a_secret_is_stored_read_and_deleted() {
        let rig = make_rig(Platform::MacOs);
        let account = server_account("s1", "a", "1").unwrap();
        assert!(rig.broker.server_secret(&account).unwrap().is_none());
        rig.broker
            .set_server_secret(&account, Secret::new(VALUE.into()))
            .unwrap();
        let read = rig.broker.server_secret(&account).unwrap().unwrap();
        assert_eq!(read.expose(), VALUE);
        rig.broker.delete_server_secret(&account).unwrap();
        assert!(rig.broker.server_secret(&account).unwrap().is_none());
        assert_eq!(rig.broker.secret_store_name(), "Keychain");

        let kwallet = make_rig(Platform::KWallet);
        kwallet.commands.reply(0, "", "");
        kwallet
            .broker
            .set_server_secret(&account, Secret::new(VALUE.into()))
            .unwrap();
        kwallet.commands.reply(0, &format!("{VALUE}\n"), "");
        let read = kwallet.broker.server_secret(&account).unwrap().unwrap();
        assert_eq!(read.expose(), VALUE);
        // Erasing a KWallet entry, then the Secret Service fallback finds nothing, as on a read.
        kwallet.commands.reply(0, "", "");
        kwallet.commands.reply(1, "", "");
        kwallet.commands.reply(0, "b false\n", "");
        kwallet.broker.delete_server_secret(&account).unwrap();
        kwallet.commands.reply(0, "", "");
        kwallet.commands.reply(1, "", "");
        kwallet.commands.reply(0, "b false\n", "");
        assert!(kwallet.broker.server_secret(&account).unwrap().is_none());
        assert_eq!(kwallet.broker.secret_store_name(), "KWallet");
    }

    #[test]
    fn the_value_goes_to_the_store_on_stdin_never_as_an_argument() {
        for platform in [Platform::KWallet, Platform::SecretService] {
            let rig = make_rig(platform);
            rig.commands.reply(0, "", "");
            rig.broker
                .set_server_secret("s1.a", Secret::new(VALUE.into()))
                .unwrap();
            let calls = rig.commands.calls();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].stdin.as_ref().unwrap().expose(), VALUE);
            assert!(calls[0].args.iter().all(|a| !a.contains(VALUE)));
        }
    }

    #[test]
    fn servers_have_a_service_of_their_own() {
        let rig = make_rig(Platform::MacOs);
        rig.keychain
            .put("switchyard-connector", "s1.a", "connector token");
        rig.keychain.put("switchyard", "s1.a", "credential");
        rig.broker
            .set_server_secret("s1.a", Secret::new(VALUE.into()))
            .unwrap();
        let read = rig.broker.server_secret("s1.a").unwrap().unwrap();
        assert_eq!(read.expose(), VALUE);
        rig.broker.delete_server_secret("s1.a").unwrap();
        assert!(rig.broker.server_secret("s1.a").unwrap().is_none());
        assert_eq!(
            rig.keychain
                .stored("switchyard-connector", "s1.a")
                .as_deref(),
            Some("connector token")
        );
        assert_eq!(
            rig.keychain.stored("switchyard", "s1.a").as_deref(),
            Some("credential")
        );
    }

    #[test]
    fn deleting_what_is_not_there_is_fine() {
        let rig = make_rig(Platform::MacOs);
        rig.broker.delete_server_secret("s1.nothing").unwrap();

        let secret_service = make_rig(Platform::SecretService);
        secret_service.commands.reply(1, "", "");
        secret_service.commands.reply(0, "b false\n", "");
        secret_service.commands.reply(1, "", "");
        secret_service
            .broker
            .delete_server_secret("s1.nothing")
            .unwrap();
    }

    #[test]
    fn an_account_that_is_not_three_plain_ids_is_refused() {
        assert_eq!(server_account("s1", "a", "1").as_deref(), Some("s1.a.1"));
        assert_eq!(
            server_account("Ab-9", "x-1", "f0").as_deref(),
            Some("Ab-9.x-1.f0")
        );
        for bad in ["", "s.1", "s 1", "a/b", "a\n", "-s1", "\u{e9}t\u{e9}"] {
            for [session, server, entry] in [[bad, "a", "1"], ["s", bad, "1"], ["s", "a", bad]] {
                assert!(
                    server_account(session, server, entry).is_none(),
                    "{session:?} {server:?} {entry:?}"
                );
            }
        }
    }

    #[test]
    fn a_locked_store_is_an_error_without_the_value() {
        let rig = make_rig(Platform::SecretService);
        rig.commands.reply(
            1,
            "",
            "secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY",
        );
        let err = rig.broker.server_secret("s1.a").unwrap_err();
        assert!(
            matches!(err, SecretsError::StoreUnavailable { .. }),
            "{err:?}"
        );
        assert!(!err.to_string().contains(VALUE));
        assert_eq!(rig.commands.calls().len(), 1);

        rig.commands.reply(
            1,
            "",
            "secret-tool: Cannot create an item in a locked collection",
        );
        let err = rig
            .broker
            .set_server_secret("s1.a", Secret::new(VALUE.into()))
            .unwrap_err();
        assert!(
            matches!(err, SecretsError::StoreUnavailable { .. }),
            "{err:?}"
        );
        assert!(!err.to_string().contains(VALUE));
    }
}
