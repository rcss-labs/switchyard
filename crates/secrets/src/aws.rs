use crate::broker::check_plain_arg;
use crate::runner::CommandSpec;
use crate::{Broker, Secret, SecretsError};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Deserialize;
use std::path::Path;
use switchyard_proto::{CredentialBinding, CredentialKind};

/// Refresh when less than this remains.
const REFRESH_MARGIN: i64 = 5 * 60;
/// Minimum STS allows; also within the 1 hour role-chaining cap.
const MIN_TTL: u32 = 900;
const MAX_TTL: u32 = 3600;

/// Credentials in the AWS `credential_process` schema (Version 1).
/// `Debug` is redacted; JSON is only produced by `to_process_json`.
#[derive(Clone)]
pub struct AwsProcessCredentials {
    pub access_key_id: String,
    pub secret_access_key: Secret,
    pub session_token: Secret,
    pub expiration: DateTime<Utc>,
}

impl AwsProcessCredentials {
    pub fn to_process_json(&self) -> String {
        serde_json::json!({
            "Version": 1,
            "AccessKeyId": self.access_key_id,
            "SecretAccessKey": self.secret_access_key.expose(),
            "SessionToken": self.session_token.expose(),
            "Expiration": self.expiration.to_rfc3339_opts(SecondsFormat::Secs, true),
        })
        .to_string()
    }
}

impl std::fmt::Debug for AwsProcessCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsProcessCredentials")
            .field("expiration", &self.expiration)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) struct CachedCreds(AwsProcessCredentials);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SsoStatus {
    /// `expires_at` is the expiry of the credentials the CLI resolved
    /// (`None` when the CLI reports none).
    Valid {
        expires_at: Option<DateTime<Utc>>,
    },
    Expired,
}

#[derive(Deserialize)]
struct StsOutput {
    #[serde(rename = "Credentials")]
    credentials: StsCreds,
}
#[derive(Deserialize)]
struct StsCreds {
    #[serde(rename = "AccessKeyId")]
    access_key_id: String,
    #[serde(rename = "SecretAccessKey")]
    secret_access_key: String,
    #[serde(rename = "SessionToken")]
    session_token: String,
    #[serde(rename = "Expiration")]
    expiration: String,
}

#[derive(Deserialize)]
struct ExportOutput {
    #[serde(rename = "Expiration", default)]
    expiration: Option<String>,
}

/// SourceIdentity / RoleSessionName allow `[\w+=,.@-]`; session tag values allow
/// letters, digits, space and `_.:/=+-@`. The intersection (minus comma) is used for both.
fn check_identity(what: &str, value: &str) -> Result<(), SecretsError> {
    let ok = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_+=.@-".contains(c));
    if ok {
        Ok(())
    } else {
        Err(SecretsError::InvalidInput(format!("bad {what}")))
    }
}

pub(crate) fn is_sso_expired(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("token has expired")
        || s.contains("sso session")
        || s.contains("aws sso login")
        || s.contains("error loading sso token")
        || s.contains("the sso session")
}

pub(crate) fn truncated(stderr: &str) -> String {
    let t: String = stderr.trim().chars().take(300).collect();
    if t.is_empty() {
        String::new()
    } else {
        format!(": {t}")
    }
}

fn parse_time(s: &str) -> Result<DateTime<Utc>, SecretsError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| SecretsError::Parse("aws"))
}

impl Broker {
    /// Assumes the binding's agent role with SourceIdentity and session tags and
    /// caches the result until 5 minutes before expiry.
    ///
    /// The source profile is an SSO profile, so this is a direct AssumeRole, not role
    /// chaining (chaining would cap duration at 1 hour; 900 s is within that anyway).
    pub fn aws_credentials(
        &self,
        binding: &CredentialBinding,
        session_id: &str,
        user: &str,
    ) -> Result<AwsProcessCredentials, SecretsError> {
        if binding.kind != CredentialKind::AwsRole {
            return Err(SecretsError::InvalidInput(
                "binding is not an AWS role".into(),
            ));
        }
        check_identity("session id", session_id)?;
        check_identity("user", user)?;
        let source_identity = format!("switchyard-{session_id}");
        if !(2..=64).contains(&source_identity.len()) {
            return Err(SecretsError::InvalidInput("session id too long".into()));
        }
        let profile = binding
            .aws_source_profile
            .as_deref()
            .ok_or_else(|| SecretsError::InvalidInput("binding has no source profile".into()))?;
        let region = binding
            .aws_region
            .as_deref()
            .ok_or_else(|| SecretsError::InvalidInput("binding has no region".into()))?;
        check_plain_arg("profile", profile)?;
        check_plain_arg("region", region)?;
        if !binding.reference.starts_with("arn:") || !binding.reference.contains(":role/") {
            return Err(SecretsError::InvalidInput(
                "reference is not a role ARN".into(),
            ));
        }
        check_plain_arg("role arn", &binding.reference)?;

        let key = (
            binding.name.clone(),
            binding.reference.clone(),
            session_id.to_string(),
        );
        let now = self.now();
        if let Some(CachedCreds(c)) = self.aws_cache.lock().unwrap().get(&key) {
            if c.expiration - Duration::seconds(REFRESH_MARGIN) > now {
                return Ok(c.clone());
            }
        }

        let ttl = binding.ttl_seconds.clamp(MIN_TTL, MAX_TTL);
        let tags = serde_json::json!([
            {"Key": "switchyard-agent", "Value": session_id},
            {"Key": "switchyard-user", "Value": user},
        ]);
        let spec = CommandSpec::new(
            "aws",
            vec![
                "sts".into(),
                "assume-role".into(),
                "--profile".into(),
                profile.into(),
                "--region".into(),
                region.into(),
                "--role-arn".into(),
                binding.reference.clone(),
                "--role-session-name".into(),
                source_identity.clone(),
                "--duration-seconds".into(),
                ttl.to_string(),
                "--source-identity".into(),
                source_identity,
                "--tags".into(),
                tags.to_string(),
                "--output".into(),
                "json".into(),
            ],
        );
        let out = self.run(&spec)?;
        if !out.success() {
            if is_sso_expired(&out.stderr) {
                return Err(SecretsError::SsoExpired);
            }
            return Err(SecretsError::Command {
                program: "aws".into(),
                code: out.code.unwrap_or(-1),
                detail: truncated(&out.stderr),
            });
        }
        // Parse errors from serde can quote input, so they are replaced by a fixed message.
        let parsed: StsOutput =
            serde_json::from_str(out.stdout.expose()).map_err(|_| SecretsError::Parse("aws"))?;
        let creds = AwsProcessCredentials {
            access_key_id: parsed.credentials.access_key_id,
            secret_access_key: Secret::new(parsed.credentials.secret_access_key),
            session_token: Secret::new(parsed.credentials.session_token),
            expiration: parse_time(&parsed.credentials.expiration)?,
        };
        self.aws_cache
            .lock()
            .unwrap()
            .insert(key, CachedCreds(creds.clone()));
        Ok(creds)
    }

    /// Whether the profile can currently produce credentials. Any CLI failure
    /// other than being unable to run `aws` is reported as `Expired`.
    pub fn sso_status(&self, profile: &str) -> Result<SsoStatus, SecretsError> {
        check_plain_arg("profile", profile)?;
        let spec = CommandSpec::new(
            "aws",
            vec![
                "configure".into(),
                "export-credentials".into(),
                "--profile".into(),
                profile.into(),
                "--format".into(),
                "process".into(),
            ],
        );
        let out = self.run(&spec)?;
        if !out.success() {
            return Ok(SsoStatus::Expired);
        }
        let parsed: ExportOutput =
            serde_json::from_str(out.stdout.expose()).map_err(|_| SecretsError::Parse("aws"))?;
        let expires_at = parsed.expiration.as_deref().map(parse_time).transpose()?;
        if expires_at.is_some_and(|e| e <= self.now()) {
            return Ok(SsoStatus::Expired);
        }
        Ok(SsoStatus::Valid { expires_at })
    }
}

fn check_config_token(what: &str, value: &str) -> Result<(), SecretsError> {
    let ok = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.@-+=".contains(c));
    if ok {
        Ok(())
    } else {
        Err(SecretsError::InvalidInput(format!("bad {what}")))
    }
}

/// POSIX single-quote quoting (botocore splits `credential_process` with shlex).
fn shell_quote(value: &str) -> Result<String, SecretsError> {
    if value.is_empty() || value.chars().any(|c| c.is_control() || c == '\'') {
        return Err(SecretsError::InvalidInput("bad yard path".into()));
    }
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c))
    {
        Ok(value.to_string())
    } else {
        Ok(format!("'{value}'"))
    }
}

/// Builds the per-agent `AWS_CONFIG_FILE`. Only AWS role bindings are included and
/// the source SSO profile is never mentioned, so personal profiles stay unreachable.
/// Assumes `yard creds aws --session <id> --binding <name>`.
pub fn aws_config_file(
    bindings: &[CredentialBinding],
    yard_path: &Path,
    session_id: &str,
) -> Result<String, SecretsError> {
    check_config_token("session id", session_id)?;
    let yard = shell_quote(
        yard_path
            .to_str()
            .ok_or_else(|| SecretsError::InvalidInput("bad yard path".into()))?,
    )?;
    let mut out = String::new();
    for b in bindings
        .iter()
        .filter(|b| b.kind == CredentialKind::AwsRole)
    {
        check_config_token("binding name", &b.name)?;
        out.push_str(&format!("[profile {}]\n", b.name));
        out.push_str(&format!(
            "credential_process = {yard} creds aws --session {session_id} --binding {}\n",
            b.name
        ));
        if let Some(region) = &b.aws_region {
            check_config_token("region", region)?;
            out.push_str(&format!("region = {region}\n"));
        }
        out.push('\n');
    }
    Ok(out)
}
