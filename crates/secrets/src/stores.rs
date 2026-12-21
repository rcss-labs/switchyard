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

impl Broker {
    /// Runs a read command whose stdout is the secret.
    fn read_secret(&self, spec: &CommandSpec) -> Result<Option<Secret>, SecretsError> {
        let out = self.run(spec)?;
        if out.success() {
            return Ok(Some(strip_newline(out.stdout.expose())));
        }
        if out.code == Some(SECURITY_NOT_FOUND) && spec.program == "security" {
            return Ok(None);
        }
        // stderr of these tools is not echoed: it can quote item names or references.
        Err(SecretsError::Command {
            program: spec.program.clone(),
            code: out.code.unwrap_or(-1),
            detail: String::new(),
        })
    }

    fn lookup(&self, service: &str, account: &str) -> Result<Option<Secret>, SecretsError> {
        check_plain_arg("item name", account)?;
        let spec = match self.platform {
            Platform::MacOs => CommandSpec::new(
                "security",
                ["find-generic-password", "-s", service, "-a", account, "-w"]
                    .map(String::from)
                    .to_vec(),
            ),
            Platform::Linux => CommandSpec::new(
                "kwallet-query",
                ["-f", service, "-r", account, KWALLET]
                    .map(String::from)
                    .to_vec(),
            ),
        };
        self.read_secret(&spec)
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
                self.read_secret(&spec)?.ok_or(SecretsError::NotFound)
            }
            CredentialKind::Keychain => {
                check_plain_arg("item name", reference)?;
                let spec = CommandSpec::new(
                    "security",
                    [
                        "find-generic-password",
                        "-s",
                        KEYCHAIN_SERVICE,
                        "-a",
                        reference,
                        "-w",
                    ]
                    .map(String::from)
                    .to_vec(),
                );
                self.read_secret(&spec)?.ok_or(SecretsError::NotFound)
            }
            CredentialKind::Kwallet => {
                check_plain_arg("item name", reference)?;
                let spec = CommandSpec::new(
                    "kwallet-query",
                    ["-f", KWALLET_FOLDER, "-r", reference, KWALLET]
                        .map(String::from)
                        .to_vec(),
                );
                self.read_secret(&spec)?.ok_or(SecretsError::NotFound)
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
        let spec = match self.platform {
            Platform::MacOs => {
                CommandSpec::new("security", vec!["-i".into()]).with_stdin(Secret::new(format!(
                    "add-generic-password -U -s {CONNECTOR_SERVICE} -a {name} -X {}\n",
                    hex(token.expose().as_bytes())
                )))
            }
            Platform::Linux => CommandSpec::new(
                "kwallet-query",
                ["-f", CONNECTOR_SERVICE, "-w", name, KWALLET]
                    .map(String::from)
                    .to_vec(),
            )
            .with_stdin(token),
        };
        let out = self.run(&spec)?;
        // `security -i` can exit 0 even when the inner command fails, so check its output.
        let inner_failed = spec.program == "security"
            && (out.stdout.expose().contains("security: ") || out.stderr.contains("security: "));
        if !out.success() || inner_failed {
            return Err(SecretsError::Command {
                program: spec.program,
                code: out.code.unwrap_or(-1),
                detail: String::new(),
            });
        }
        Ok(())
    }
}
