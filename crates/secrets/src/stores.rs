use crate::broker::check_plain_arg;
use crate::runner::CommandSpec;
use crate::servers::SERVER_SERVICE;
use crate::{Broker, Platform, Secret, SecretsError};
use switchyard_proto::{CredentialBinding, CredentialKind, SourceKind};

const KEYCHAIN_SERVICE: &str = "switchyard";
const CONNECTOR_SERVICE: &str = "switchyard-connector";
const KWALLET_FOLDER: &str = "switchyard";
const KWALLET: &str = "kdewallet";
/// Account under which the 1Password service account token is stored.
const OP_TOKEN_ACCOUNT: &str = "op-service-account";
/// Account of the Yumdrake token that agents get. It is no inbox source, so it has no kind.
const YUMDRAKE_AGENTS_ACCOUNT: &str = "yumdrake_agents";

fn source_name(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Jira => "jira",
        SourceKind::Github => "github",
        SourceKind::Slack => "slack",
        SourceKind::Yumdrake => "yumdrake",
        SourceKind::Aws => "aws",
    }
}

/// The store entry of a binding: its reference, or its name when that is empty.
fn item_name(binding: &CredentialBinding) -> &str {
    if binding.reference.is_empty() {
        &binding.name
    } else {
        &binding.reference
    }
}

/// `op` with the service account token, and never the owner's own login.
pub(crate) fn op_command(args: &[&str], token: Secret) -> CommandSpec {
    CommandSpec::new("op", args.iter().map(|a| (*a).into()).collect())
        .with_env("OP_SERVICE_ACCOUNT_TOKEN", token)
        .without_env_prefix("OP_SESSION_")
        .without_env_prefix("OP_CONNECT_")
        .without_env_prefix("OP_ACCOUNT")
}

fn strip_newline(s: &str) -> Secret {
    Secret::new(s.strip_suffix('\n').unwrap_or(s).to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Store {
    Keychain,
    KWallet,
    SecretService,
}

impl Store {
    fn name(self) -> &'static str {
        match self {
            Store::Keychain => "keychain",
            Store::KWallet => "kwallet",
            Store::SecretService => "secret-service",
        }
    }
}

fn keychain_unavailable(e: &crate::KeychainError) -> SecretsError {
    SecretsError::StoreUnavailable {
        store: Store::Keychain.name(),
        detail: format!(": {}", e.0),
    }
}

/// Services whose entries are removed by erasing them: KWallet cannot delete an entry.
fn erased_when_empty(service: &str) -> bool {
    service == CONNECTOR_SERVICE || service == SERVER_SERVICE
}

fn truncated(stderr: &str) -> String {
    let t: String = stderr.trim().chars().take(200).collect();
    if t.is_empty() {
        String::new()
    } else {
        format!(": {t}")
    }
}

impl Broker {
    pub(crate) fn primary_store(&self) -> Store {
        match self.platform {
            Platform::MacOs => Store::Keychain,
            Platform::KWallet => Store::KWallet,
            Platform::SecretService => Store::SecretService,
        }
    }

    fn fallback_store(&self) -> Option<Store> {
        match self.platform {
            Platform::MacOs => None,
            Platform::KWallet => Some(Store::SecretService),
            Platform::SecretService => Some(Store::KWallet),
        }
    }

    /// Reads from one store. `Ok(None)` means the entry does not exist; a locked,
    /// missing or unreachable store is an error. Command stderr is only echoed for
    /// `secret-tool` and `kwallet-query`, which never see the secret value in argv or stdin
    /// on reads.
    fn lookup_in(
        &self,
        store: Store,
        service: &str,
        account: &str,
    ) -> Result<Option<Secret>, SecretsError> {
        check_plain_arg("item name", account)?;
        if store == Store::Keychain {
            return self
                .keychain
                .get(service, account)
                .map_err(|e| keychain_unavailable(&e));
        }
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let spec = match store {
            Store::Keychain => unreachable!("handled in process above"),
            Store::KWallet => CommandSpec::new(
                "kwallet-query",
                args(&["-f", service, "-r", account, KWALLET]),
            ),
            Store::SecretService => CommandSpec::new(
                "secret-tool",
                args(&["lookup", "service", service, "account", account]),
            ),
        };
        let out = self.run(&spec)?;
        match (store, out.code) {
            (Store::KWallet, Some(0)) => {
                let value = strip_newline(out.stdout.expose());
                // A connector token or a server secret is removed by erasing it (see `remove_from`).
                Ok((!erased_when_empty(service) || !value.is_empty()).then_some(value))
            }
            (Store::SecretService, Some(0)) => {
                Ok(Some(Secret::new(out.stdout.expose().to_string())))
            }
            // secret-tool exits 1 with no message both when nothing matches and when the
            // keyring is locked or missing, so the default collection is checked.
            (Store::SecretService, Some(1)) if out.stderr.trim().is_empty() => {
                self.check_default_collection()?;
                Ok(None)
            }
            // kwallet-query prints "Wallet <name> not found" when the wallet was never
            // created. Missing-entry behaviour of a wallet that exists is UNVERIFIED (no
            // headless KWallet): any other failure is reported as unavailable too.
            (Store::KWallet, _) => Err(SecretsError::StoreUnavailable {
                store: store.name(),
                detail: format!(
                    "{}; set up KWallet or set SWITCHYARD_SECRET_STORE=secret-service",
                    truncated(&out.stderr)
                ),
            }),
            (store, _) => Err(SecretsError::StoreUnavailable {
                store: store.name(),
                detail: truncated(&out.stderr),
            }),
        }
    }

    /// Confirms the Secret Service default collection exists and is unlocked, so that a
    /// silent `secret-tool lookup` miss really means "no entry". If `busctl` cannot be run
    /// the check is skipped (the miss is then unverified).
    fn check_default_collection(&self) -> Result<(), SecretsError> {
        let spec = CommandSpec::new(
            "busctl",
            [
                "--user",
                "get-property",
                "org.freedesktop.secrets",
                "/org/freedesktop/secrets/aliases/default",
                "org.freedesktop.Secret.Collection",
                "Locked",
            ]
            .map(String::from)
            .to_vec(),
        );
        let Ok(out) = self.runner.run(&spec) else {
            return Ok(());
        };
        let unavailable = |detail: &str| SecretsError::StoreUnavailable {
            store: Store::SecretService.name(),
            detail: format!(": {detail}"),
        };
        if !out.success() {
            return Err(unavailable(
                "no default keyring found; create and unlock one (for example in Passwords and Keys)",
            ));
        }
        if out.stdout.expose().trim() == "b true" {
            return Err(unavailable("the default keyring is locked; unlock it"));
        }
        Ok(())
    }

    /// Reads from the platform's store; on Linux, an entry missing there is also looked
    /// up in the other store so a changed detection result never hides a stored token.
    /// A locked or unreachable primary store is an error without fallback.
    pub(crate) fn lookup(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<Secret>, SecretsError> {
        if let Some(found) = self.lookup_in(self.primary_store(), service, account)? {
            return Ok(Some(found));
        }
        match self.fallback_store() {
            Some(other) => Ok(self.lookup_in(other, service, account).unwrap_or(None)),
            None => Ok(None),
        }
    }

    fn require(&self, store: Store, service: &str, account: &str) -> Result<Secret, SecretsError> {
        self.lookup_in(store, service, account)?
            .ok_or(SecretsError::NotFound)
    }

    /// Reads a secret from the store named by the binding kind.
    /// Keychain items live under service `switchyard`, with the reference as account
    /// (the binding's name when empty); KWallet entries under folder `switchyard`.
    pub fn resolve(&self, binding: &CredentialBinding) -> Result<Secret, SecretsError> {
        let reference = binding.reference.as_str();
        let item = item_name(binding);
        match binding.kind {
            CredentialKind::OnePassword => {
                if !reference.starts_with("op://") || reference.chars().any(|c| c.is_control()) {
                    return Err(SecretsError::InvalidInput("not an op:// reference".into()));
                }
                // Never fall back to the owner's ambient `op` login (design 9.3):
                // without the service account token, `op` is not run at all.
                let token = self.op_service_account_token()?.ok_or_else(|| {
                    SecretsError::NotConfigured("1Password service account token".into())
                })?;
                let spec = op_command(&["read", "--no-newline", reference], token);
                let out = self.run(&spec)?;
                if !out.success() {
                    // stderr is not echoed: it can quote vault or item names.
                    return Err(SecretsError::Command {
                        program: "op".into(),
                        code: out.code.unwrap_or(-1),
                        detail: String::new(),
                    });
                }
                Ok(strip_newline(out.stdout.expose()))
            }
            CredentialKind::Keychain => self.require(Store::Keychain, KEYCHAIN_SERVICE, item),
            CredentialKind::Kwallet => self.require(Store::KWallet, KWALLET_FOLDER, item),
            CredentialKind::SecretService => {
                self.require(Store::SecretService, KEYCHAIN_SERVICE, item)
            }
            CredentialKind::Env => (self.env_lookup)(reference)
                .map(Secret::new)
                .ok_or(SecretsError::NotFound),
            CredentialKind::AwsSecretsManager => self.secrets_manager_get(binding),
            CredentialKind::AwsRole => Err(SecretsError::Unsupported(
                "AWS role bindings are not plain secrets; use aws_credentials".into(),
            )),
        }
    }

    /// Writes the value of a credential to where `resolve` reads it. Credentials never use
    /// the connector tokens' service, so no name can collide with one.
    pub fn save_secret(
        &self,
        binding: &CredentialBinding,
        value: Secret,
    ) -> Result<(), SecretsError> {
        let (store, service) = match binding.kind {
            CredentialKind::Keychain => (Store::Keychain, KEYCHAIN_SERVICE),
            CredentialKind::Kwallet => (Store::KWallet, KWALLET_FOLDER),
            CredentialKind::SecretService => (Store::SecretService, KEYCHAIN_SERVICE),
            CredentialKind::AwsSecretsManager => return self.secrets_manager_save(binding, value),
            CredentialKind::OnePassword | CredentialKind::Env | CredentialKind::AwsRole => {
                return Err(SecretsError::InvalidInput(
                    "a value can only be saved to a key store or AWS Secrets Manager".into(),
                ))
            }
        };
        self.store_in(store, service, item_name(binding), value)
    }

    /// The daemon's own connector token (Keychain on macOS, KWallet on Linux).
    pub fn connector_token(&self, source: SourceKind) -> Result<Option<Secret>, SecretsError> {
        self.lookup(CONNECTOR_SERVICE, source_name(source))
    }

    /// The 1Password service account token (limited to the Agents vault).
    pub fn op_service_account_token(&self) -> Result<Option<Secret>, SecretsError> {
        self.lookup(CONNECTOR_SERVICE, OP_TOKEN_ACCOUNT)
    }

    pub fn yumdrake_agents_token(&self) -> Result<Option<Secret>, SecretsError> {
        self.lookup(CONNECTOR_SERVICE, YUMDRAKE_AGENTS_ACCOUNT)
    }

    pub fn has_yumdrake_agents_token(&self) -> Result<bool, SecretsError> {
        self.has(YUMDRAKE_AGENTS_ACCOUNT)
    }

    pub fn set_yumdrake_agents_token(&self, token: Secret) -> Result<(), SecretsError> {
        self.store_in(
            self.primary_store(),
            CONNECTOR_SERVICE,
            YUMDRAKE_AGENTS_ACCOUNT,
            token,
        )
    }

    pub fn delete_yumdrake_agents_token(&self) -> Result<(), SecretsError> {
        self.remove(CONNECTOR_SERVICE, YUMDRAKE_AGENTS_ACCOUNT)
    }

    /// Whether a token is stored, for showing it. On macOS this never asks the owner.
    pub fn has_connector_token(&self, source: SourceKind) -> Result<bool, SecretsError> {
        self.has(source_name(source))
    }

    pub fn has_op_service_account_token(&self) -> Result<bool, SecretsError> {
        self.has(OP_TOKEN_ACCOUNT)
    }

    pub fn delete_connector_token(&self, source: SourceKind) -> Result<(), SecretsError> {
        self.remove(CONNECTOR_SERVICE, source_name(source))
    }

    pub fn delete_op_service_account_token(&self) -> Result<(), SecretsError> {
        self.remove(CONNECTOR_SERVICE, OP_TOKEN_ACCOUNT)
    }

    /// Removes an entry from every store `lookup` reads, so none comes back.
    pub(crate) fn remove(&self, service: &str, account: &str) -> Result<(), SecretsError> {
        self.remove_from(self.primary_store(), service, account)?;
        if let Some(other) = self.fallback_store() {
            // As on reads, a second store that is not there is not an error. A token that is
            // there and stays is one. A wallet that is only the second store gets no entry it did
            // not have.
            if let Ok(Some(_)) = self.lookup_in(other, service, account) {
                self.remove_from(other, service, account)?;
            }
        }
        Ok(())
    }

    fn remove_from(&self, store: Store, service: &str, account: &str) -> Result<(), SecretsError> {
        check_plain_arg("item name", account)?;
        match store {
            Store::Keychain => self
                .keychain
                .delete(service, account)
                .map_err(|e| keychain_unavailable(&e)),
            // `kwallet-query` cannot remove an entry, so its value is erased.
            Store::KWallet => {
                let nothing = Secret::new(String::new());
                self.store_in(store, service, account, nothing)
            }
            Store::SecretService => {
                // `clear` fails silently when there is nothing, so it is looked up first.
                if self.lookup_in(store, service, account)?.is_none() {
                    return Ok(());
                }
                let spec = CommandSpec::new(
                    "secret-tool",
                    ["clear", "service", service, "account", account]
                        .map(String::from)
                        .to_vec(),
                );
                let out = self.run(&spec)?;
                match out.success() {
                    true => Ok(()),
                    false => Err(SecretsError::StoreUnavailable {
                        store: store.name(),
                        detail: truncated(&out.stderr),
                    }),
                }
            }
        }
    }

    fn has(&self, account: &str) -> Result<bool, SecretsError> {
        if self.primary_store() == Store::Keychain {
            return self
                .keychain
                .exists(CONNECTOR_SERVICE, account)
                .map_err(|e| keychain_unavailable(&e));
        }
        Ok(self.lookup(CONNECTOR_SERVICE, account)?.is_some())
    }

    pub fn set_op_service_account_token(&self, token: Secret) -> Result<(), SecretsError> {
        self.store_in(
            self.primary_store(),
            CONNECTOR_SERVICE,
            OP_TOKEN_ACCOUNT,
            token,
        )
    }

    /// Stores a connector token without putting it in argv.
    ///
    /// macOS: the `security` tool, with the value on stdin (see the `keychain` module).
    /// Linux: `kwallet-query -w` reads the value from stdin.
    pub fn set_connector_token(
        &self,
        source: SourceKind,
        token: Secret,
    ) -> Result<(), SecretsError> {
        let name = source_name(source);
        self.store_in(self.primary_store(), CONNECTOR_SERVICE, name, token)
    }

    pub(crate) fn store_in(
        &self,
        store: Store,
        service: &str,
        name: &str,
        token: Secret,
    ) -> Result<(), SecretsError> {
        check_plain_arg("item name", name)?;
        let spec = match store {
            Store::Keychain => {
                return self
                    .keychain
                    .set(service, name, &token)
                    .map_err(|e| keychain_unavailable(&e));
            }
            Store::KWallet => CommandSpec::new(
                "kwallet-query",
                ["-f", service, "-w", name, KWALLET]
                    .map(String::from)
                    .to_vec(),
            )
            .with_stdin(token),
            Store::SecretService => CommandSpec::new(
                "secret-tool",
                vec![
                    "store".into(),
                    format!("--label=Switchyard {name}"),
                    "service".into(),
                    service.into(),
                    "account".into(),
                    name.into(),
                ],
            )
            .with_stdin(token),
        };
        let out = self.run(&spec)?;
        if out.success() {
            return Ok(());
        }
        Err(SecretsError::StoreUnavailable {
            store: store.name(),
            detail: truncated(&out.stderr),
        })
    }
}
