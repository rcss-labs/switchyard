use crate::broker::check_plain_arg;
use crate::runner::CommandSpec;
use crate::{Broker, Platform, Secret, SecretsError};
use switchyard_proto::{CredentialBinding, CredentialKind, SourceKind};

const KEYCHAIN_SERVICE: &str = "switchyard";
const CONNECTOR_SERVICE: &str = "switchyard-connector";
const KWALLET_FOLDER: &str = "switchyard";
const KWALLET: &str = "kdewallet";
/// `security` exit code for "item not found".
/// Account under which the 1Password service account token is stored.
const OP_TOKEN_ACCOUNT: &str = "op-service-account";
/// `security` exit code for "item not found".
const SECURITY_NOT_FOUND: i32 = 44;

fn source_name(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Jira => "jira",
        SourceKind::Github => "github",
        SourceKind::Slack => "slack",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn strip_newline(s: &str) -> Secret {
    Secret::new(s.strip_suffix('\n').unwrap_or(s).to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Store {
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

fn truncated(stderr: &str) -> String {
    let t: String = stderr.trim().chars().take(200).collect();
    if t.is_empty() {
        String::new()
    } else {
        format!(": {t}")
    }
}

impl Broker {
    fn primary_store(&self) -> Store {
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
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let spec = match store {
            Store::Keychain => CommandSpec::new(
                "security",
                args(&["find-generic-password", "-s", service, "-a", account, "-w"]),
            ),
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
            (Store::Keychain, Some(0)) | (Store::KWallet, Some(0)) => {
                Ok(Some(strip_newline(out.stdout.expose())))
            }
            (Store::SecretService, Some(0)) => {
                Ok(Some(Secret::new(out.stdout.expose().to_string())))
            }
            (Store::Keychain, Some(SECURITY_NOT_FOUND)) => Ok(None),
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
            (Store::Keychain, code) => Err(SecretsError::Command {
                program: spec.program,
                code: code.unwrap_or(-1),
                detail: String::new(),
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
    fn lookup(&self, service: &str, account: &str) -> Result<Option<Secret>, SecretsError> {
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
    /// Keychain items live under service `switchyard`, with the reference as account;
    /// KWallet entries under folder `switchyard`.
    pub fn resolve(&self, binding: &CredentialBinding) -> Result<Secret, SecretsError> {
        let reference = binding.reference.as_str();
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
                let spec = CommandSpec::new(
                    "op",
                    vec!["read".into(), "--no-newline".into(), reference.into()],
                )
                .with_env("OP_SERVICE_ACCOUNT_TOKEN", token)
                .without_env_prefix("OP_SESSION_")
                .without_env_prefix("OP_CONNECT_")
                .without_env_prefix("OP_ACCOUNT");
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
            CredentialKind::Keychain => self.require(Store::Keychain, KEYCHAIN_SERVICE, reference),
            CredentialKind::Kwallet => self.require(Store::KWallet, KWALLET_FOLDER, reference),
            CredentialKind::SecretService => {
                self.require(Store::SecretService, KEYCHAIN_SERVICE, reference)
            }
            CredentialKind::Env => (self.env_lookup)(reference)
                .map(Secret::new)
                .ok_or(SecretsError::NotFound),
            CredentialKind::AwsRole => Err(SecretsError::Unsupported(
                "AWS role bindings are not plain secrets; use aws_credentials".into(),
            )),
        }
    }

    /// The daemon's own connector token (Keychain on macOS, KWallet on Linux).
    pub fn connector_token(&self, source: SourceKind) -> Result<Option<Secret>, SecretsError> {
        self.lookup(CONNECTOR_SERVICE, source_name(source))
    }

    /// The 1Password service account token (limited to the Agents vault).
    pub fn op_service_account_token(&self) -> Result<Option<Secret>, SecretsError> {
        self.lookup(CONNECTOR_SERVICE, OP_TOKEN_ACCOUNT)
    }

    pub fn set_op_service_account_token(&self, token: Secret) -> Result<(), SecretsError> {
        self.store(OP_TOKEN_ACCOUNT, token)
    }

    /// Stores a connector token without putting it in argv.
    ///
    /// macOS: `security add-generic-password -w <value>` exposes the value in argv, and
    /// `-w` as the last option prompts on the tty. Instead `security -i` reads the command
    /// from stdin, with the value hex-encoded (`-X`) so any bytes are safe in the line.
    /// Linux: `kwallet-query -w` reads the value from stdin.
    pub fn set_connector_token(
        &self,
        source: SourceKind,
        token: Secret,
    ) -> Result<(), SecretsError> {
        self.store(source_name(source), token)
    }

    fn store(&self, name: &str, token: Secret) -> Result<(), SecretsError> {
        check_plain_arg("item name", name)?;
        let store = self.primary_store();
        let spec = match store {
            Store::Keychain => {
                CommandSpec::new("security", vec!["-i".into()]).with_stdin(Secret::new(format!(
                    "add-generic-password -U -s {CONNECTOR_SERVICE} -a {name} -X {}\n",
                    hex(token.expose().as_bytes())
                )))
            }
            Store::KWallet => CommandSpec::new(
                "kwallet-query",
                ["-f", CONNECTOR_SERVICE, "-w", name, KWALLET]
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
                    CONNECTOR_SERVICE.into(),
                    "account".into(),
                    name.into(),
                ],
            )
            .with_stdin(token),
        };
        let out = self.run(&spec)?;
        // `security -i` can exit 0 even when the inner command fails, so check its output.
        let inner_failed = store == Store::Keychain
            && (out.stdout.expose().contains("security: ") || out.stderr.contains("security: "));
        if out.success() && !inner_failed {
            return Ok(());
        }
        Err(match store {
            Store::Keychain => SecretsError::Command {
                program: spec.program,
                code: out.code.unwrap_or(-1),
                detail: String::new(),
            },
            _ => SecretsError::StoreUnavailable {
                store: store.name(),
                detail: truncated(&out.stderr),
            },
        })
    }
}
