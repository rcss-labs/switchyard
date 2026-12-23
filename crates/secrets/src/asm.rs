//! Secrets of `aws_secrets_manager` bindings, read and written with the `aws` CLI.
//!
//! A reference is a secret name or ARN; `id#key` picks one key of a JSON secret. The value
//! only travels through the CLI's stdin and stdout.

use crate::aws::{is_sso_expired, truncated};
use crate::broker::check_plain_arg;
use crate::runner::CommandSpec;
use crate::{Broker, Secret, SecretsError};
use serde::Deserialize;
use serde_json::value::{to_raw_value, RawValue};
use serde_json::Value;
use std::collections::BTreeMap;
use switchyard_proto::CredentialBinding;

/// What `aws` prints when there is no secret of that name.
const MISSING: &str = "ResourceNotFoundException";

#[derive(Deserialize)]
struct GetOutput {
    /// Absent for a binary secret.
    #[serde(rename = "SecretString", default)]
    secret_string: Option<String>,
}

struct Target<'a> {
    profile: &'a str,
    region: &'a str,
    id: &'a str,
    key: Option<&'a str>,
}

fn target(binding: &CredentialBinding) -> Result<Target<'_>, SecretsError> {
    let profile = binding
        .aws_source_profile
        .as_deref()
        .ok_or_else(|| SecretsError::InvalidInput("binding has no source profile".into()))?;
    let region = binding
        .aws_region
        .as_deref()
        .ok_or_else(|| SecretsError::InvalidInput("binding has no region".into()))?;
    let (id, key) = match binding.reference.split_once('#') {
        Some((id, key)) => (id, (!key.is_empty()).then_some(key)),
        None => (binding.reference.as_str(), None),
    };
    let id = if id.is_empty() { &binding.name } else { id };
    check_plain_arg("profile", profile)?;
    check_plain_arg("region", region)?;
    check_plain_arg("secret name", id)?;
    Ok(Target {
        profile,
        region,
        id,
        key,
    })
}

/// The values stay text: a number read and written again may not be the same one.
type Object = BTreeMap<String, Box<RawValue>>;

/// Parse errors from serde can quote input, so they are replaced by a fixed message.
fn json_object(secret: &Secret) -> Result<Object, SecretsError> {
    serde_json::from_str(secret.expose())
        .map_err(|_| SecretsError::InvalidInput("the secret is not a JSON object".into()))
}

impl Broker {
    pub(crate) fn secrets_manager_get(
        &self,
        binding: &CredentialBinding,
    ) -> Result<Secret, SecretsError> {
        let target = target(binding)?;
        let secret = self.get_secret_string(&target)?;
        let Some(key) = target.key else {
            return Ok(secret);
        };
        let Some(value) = json_object(&secret)?.remove(key) else {
            return Err(SecretsError::NotFound);
        };
        match serde_json::from_str(value.get()) {
            Ok(Value::String(value)) => Ok(Secret::new(value)),
            Ok(Value::Null) => Err(SecretsError::NotFound),
            _ => Ok(Secret::new(value.get().into())),
        }
    }

    /// Creates the secret, or puts a new value when it exists. With `#key`, only that key
    /// changes.
    pub(crate) fn secrets_manager_save(
        &self,
        binding: &CredentialBinding,
        value: Secret,
    ) -> Result<(), SecretsError> {
        let target = target(binding)?;
        let value = match target.key {
            None => value,
            Some(key) => {
                let mut object = match self.get_secret_string(&target) {
                    Ok(current) => json_object(&current)?,
                    Err(SecretsError::NotFound) => Object::new(),
                    Err(e) => return Err(e),
                };
                let unwritable = |_| SecretsError::InvalidInput("the value is not text".into());
                object.insert(
                    key.into(),
                    to_raw_value(value.expose()).map_err(unwritable)?,
                );
                Secret::new(serde_json::to_string(&object).map_err(unwritable)?)
            }
        };
        match self.write_secret(&target, "put-secret-value", "--secret-id", &value) {
            // An ARN names a secret that exists; it cannot be the name of a new one.
            Err(SecretsError::NotFound) if !target.id.starts_with("arn:") => {
                self.write_secret(&target, "create-secret", "--name", &value)
            }
            other => other,
        }
    }

    fn get_secret_string(&self, target: &Target) -> Result<Secret, SecretsError> {
        let spec = secretsmanager(target, "get-secret-value", &["--secret-id", target.id]);
        let out = self.run(&spec)?;
        if !out.success() {
            return Err(failure(out.code, &out.stderr, truncated(&out.stderr)));
        }
        let parsed: GetOutput =
            serde_json::from_str(out.stdout.expose()).map_err(|_| SecretsError::Parse("aws"))?;
        parsed.secret_string.map(Secret::new).ok_or_else(|| {
            SecretsError::Unsupported("binary secrets cannot be used as a credential".into())
        })
    }

    fn write_secret(
        &self,
        target: &Target,
        command: &str,
        id_option: &str,
        value: &Secret,
    ) -> Result<(), SecretsError> {
        // `aws` refuses `--cli-input-json` from stdin; the value alone it takes as it is.
        let rest = [id_option, target.id, "--secret-string", "file:///dev/stdin"];
        let spec = secretsmanager(target, command, &rest)
            .with_stdin(Secret::new(value.expose().into()))
            // Core's environment may have no locale; the value need not be ASCII.
            .with_env("AWS_CLI_FILE_ENCODING", Secret::new("UTF-8".into()));
        let out = self.run(&spec)?;
        if out.success() {
            return Ok(());
        }
        // Only an answer of the service is echoed: a complaint about the input could quote it.
        let detail = if out.stderr.contains("An error occurred (") {
            truncated(&out.stderr)
        } else {
            String::new()
        };
        Err(failure(out.code, &out.stderr, detail))
    }
}

fn secretsmanager(target: &Target, command: &str, rest: &[&str]) -> CommandSpec {
    let mut args = vec!["secretsmanager", command];
    args.extend(["--profile", target.profile, "--region", target.region]);
    args.extend(rest);
    args.extend(["--output", "json"]);
    CommandSpec::new("aws", args.into_iter().map(String::from).collect())
}

fn failure(code: Option<i32>, stderr: &str, detail: String) -> SecretsError {
    if is_sso_expired(stderr) {
        SecretsError::SsoExpired
    } else if stderr.contains(MISSING) {
        SecretsError::NotFound
    } else {
        SecretsError::Command {
            program: "aws".into(),
            code: code.unwrap_or(-1),
            detail,
        }
    }
}
