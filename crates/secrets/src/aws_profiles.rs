//! The owner's SSO profiles, and the few questions Switchyard asks AWS with them.
//! Nothing here takes a role, signs in, or changes anything in AWS.

use crate::aws::is_sso_expired;
use crate::broker::check_plain_arg;
use crate::runner::{CommandRunner, CommandSpec};
use crate::Secret;
use chrono::NaiveDate;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// How long one question may take.
const TIMEOUT: Duration = Duration::from_secs(20);
/// For the questions that belong to no region: who the profile is, and Cost Explorer.
const GLOBAL_REGION: &str = "us-east-1";
/// Variables of Core that would sign in as someone else than the profile, or take a role.
const OTHER_LOGINS: [&str; 7] = [
    "AWS_ACCESS_KEY",
    "AWS_SECRET",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_PROFILE",
    "AWS_DEFAULT_PROFILE",
    "AWS_ROLE_",
];
const WEB_IDENTITY: &str = "AWS_WEB_IDENTITY";

/// What a profile signs in with. Profiles with the same login expire together.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SsoLogin {
    /// The name of an `sso-session` section.
    Session(String),
    /// The older form, with `sso_start_url` in the profile itself.
    StartUrl(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsoProfile {
    pub name: String,
    pub account_id: String,
    pub region: Option<String>,
    pub login: SsoLogin,
}

/// The SSO profiles in the text of an AWS configuration file, in its order. A profile that
/// takes a role or holds keys is not one, and neither is one whose name `aws` could take
/// for something else.
pub fn sso_profiles(config: &str) -> Vec<SsoProfile> {
    let mut sections: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut current = None;
    // The indentation of the last setting: deeper lines continue it.
    let mut setting_indent: Option<usize> = None;
    for line in config.split('\n') {
        let text = line.trim();
        if text.is_empty() || text.starts_with(['#', ';']) {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if setting_indent.is_some_and(|outer| indent > outer) {
            continue;
        }
        if let Some(header) = text.strip_prefix('[') {
            setting_indent = None;
            current = header
                .rsplit_once(']')
                .and_then(|(header, _)| profile_name(header))
                .map(|name| {
                    sections
                        .iter()
                        .position(|(known, _)| *known == name)
                        .unwrap_or_else(|| {
                            sections.push((name, BTreeMap::new()));
                            sections.len() - 1
                        })
                });
            continue;
        }
        setting_indent = Some(indent);
        if let (Some(at), Some((key, value))) = (current, text.split_once('=')) {
            sections[at]
                .1
                .insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    sections
        .into_iter()
        .filter_map(|(name, settings)| sso_profile(name, &settings))
        .collect()
}

/// The profile that a section header names, read as the `aws` command reads it.
fn profile_name(header: &str) -> Option<String> {
    if header == "default" {
        return Some(header.into());
    }
    let rest = header.strip_prefix("profile")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_matches([' ', '\t']);
    let quoted = ['"', '\'']
        .iter()
        .find_map(|q| rest.strip_prefix(*q)?.strip_suffix(*q));
    match quoted {
        Some(name) => Some(name.into()),
        None => (!rest.contains([' ', '\t'])).then(|| rest.into()),
    }
}

fn sso_profile(name: String, settings: &BTreeMap<String, String>) -> Option<SsoProfile> {
    let has_other_access = [
        "role_arn",
        "web_identity_token_file",
        "credential_process",
        "aws_access_key_id",
        "aws_secret_access_key",
        "aws_session_token",
    ]
    .iter()
    .any(|key| settings.contains_key(*key));
    if has_other_access || check_plain_arg("profile", &name).is_err() {
        return None;
    }
    let value = |key: &str| settings.get(key).filter(|v| !v.is_empty()).cloned();
    let login = match value("sso_session") {
        Some(session) => SsoLogin::Session(session),
        None => SsoLogin::StartUrl(value("sso_start_url")?),
    };
    Some(SsoProfile {
        account_id: value("sso_account_id")?,
        region: value("region"),
        name,
        login,
    })
}

/// Why a question has no answer. None of them holds an account id or a token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AwsError {
    #[error("the AWS login has expired")]
    Expired,
    /// The action that is not allowed, such as `cloudwatch:DescribeAlarms`.
    #[error("not allowed: {0}")]
    Denied(String),
    #[error("the aws command is not installed")]
    Missing,
    #[error("the aws command is too old")]
    OldCli,
    #[error("AWS asked to slow down")]
    Throttled,
    #[error("AWS did not answer")]
    NoAnswer,
    #[error("aws: {0}")]
    Other(String),
}

/// Asks AWS through the `aws` command, which finds and renews the SSO login itself.
/// The calls block for up to 20 seconds.
#[derive(Clone)]
pub struct AwsCli {
    runner: Arc<dyn CommandRunner>,
}

impl AwsCli {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Self {
        AwsCli { runner }
    }

    /// The account that the profile signs in to. Free of charge.
    pub fn identity(&self, profile: &str) -> Result<String, AwsError> {
        #[derive(Deserialize)]
        struct Identity {
            #[serde(rename = "Account")]
            account: String,
        }
        let spec = question(profile, GLOBAL_REGION, &["sts", "get-caller-identity"])?;
        let answer = self.ask(&spec, "sts:GetCallerIdentity")?;
        serde_json::from_str::<Identity>(&answer)
            .map(|identity| identity.account)
            .map_err(|_| AwsError::Other("unreadable answer".into()))
    }

    /// The alarms in state `ALARM`, without their tags.
    pub fn firing(&self, profile: &str, region: &str) -> Result<String, AwsError> {
        let spec = question(
            profile,
            region,
            &[
                "cloudwatch",
                "describe-alarms",
                "--state-value",
                "ALARM",
                // Without these, AWS answers metric alarms only.
                "--alarm-types",
                "MetricAlarm",
                "CompositeAlarm",
                "LogAlarm",
            ],
        )?;
        self.ask(&spec, "cloudwatch:DescribeAlarms")
    }

    pub fn tags(&self, profile: &str, region: &str, arn: &str) -> Result<String, AwsError> {
        plain("ARN", arn)?;
        let spec = question(
            profile,
            region,
            &[
                "cloudwatch",
                "list-tags-for-resource",
                "--resource-arn",
                arn,
            ],
        )?;
        self.ask(&spec, "cloudwatch:ListTagsForResource")
    }

    /// The first page of the cost anomalies since `since`. AWS charges for this question, so it
    /// is sent once: no retry, and no further page.
    pub fn anomalies(&self, profile: &str, since: NaiveDate) -> Result<String, AwsError> {
        let interval = format!("StartDate={}", since.format("%Y-%m-%d"));
        let spec = question(
            profile,
            GLOBAL_REGION,
            &[
                "ce",
                "get-anomalies",
                "--date-interval",
                &interval,
                "--no-paginate",
            ],
        )?
        .with_env("AWS_MAX_ATTEMPTS", Secret::new("1".into()));
        self.ask(&spec, "ce:GetAnomalies")
    }

    /// The major version of the `aws` command.
    pub fn version(&self) -> Result<u32, AwsError> {
        let out = self.run(&command(vec!["--version".into()]))?;
        // Version 1 on Python 2 writes it to stderr.
        [out.stdout.expose(), &out.stderr]
            .iter()
            .find_map(|text| {
                let (_, version) = text.split_once("aws-cli/")?;
                version.split('.').next()?.parse().ok()
            })
            .ok_or_else(|| AwsError::Other("unknown version".into()))
    }

    fn run(&self, spec: &CommandSpec) -> Result<crate::CommandOutput, AwsError> {
        self.runner.run(spec).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AwsError::Missing,
            std::io::ErrorKind::TimedOut => AwsError::NoAnswer,
            kind => AwsError::Other(kind.to_string()),
        })
    }

    fn ask(&self, spec: &CommandSpec, action: &str) -> Result<String, AwsError> {
        let out = self.run(spec)?;
        if out.success() {
            Ok(out.stdout.expose().to_string())
        } else {
            Err(what_went_wrong(&out.stderr, action))
        }
    }
}

fn command(args: Vec<String>) -> CommandSpec {
    let mut spec = CommandSpec::new("aws", args)
        .with_timeout(TIMEOUT)
        // No question may open a browser or wait for someone to type.
        .with_env("BROWSER", Secret::new("/usr/bin/false".into()))
        .with_env("AWS_CLI_AUTO_PROMPT", Secret::new("off".into()));
    for prefix in OTHER_LOGINS.iter().chain([&WEB_IDENTITY]) {
        spec = spec.without_env_prefix(prefix);
    }
    spec
}

fn plain(what: &str, value: &str) -> Result<(), AwsError> {
    check_plain_arg(what, value).map_err(|_| AwsError::Other(format!("bad {what}")))
}

fn question(profile: &str, region: &str, words: &[&str]) -> Result<CommandSpec, AwsError> {
    plain("profile name", profile)?;
    plain("region", region)?;
    let args = words
        .iter()
        .chain(&[
            "--profile",
            profile,
            "--region",
            region,
            "--output",
            "json",
            "--no-cli-pager",
        ])
        .map(|arg| arg.to_string())
        .collect();
    Ok(command(args))
}

/// Reads the error text of the `aws` command. `action` is what was asked, for a refusal that
/// does not name it.
fn what_went_wrong(stderr: &str, action: &str) -> AwsError {
    let text = stderr.to_ascii_lowercase();
    // The error code in "An error occurred (Code) when calling ...".
    let code = text
        .split_once("an error occurred (")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map_or("", |(code, _)| code);
    if text.contains("unknown options: --no-cli-pager") {
        return AwsError::OldCli;
    }
    match code {
        "accessdenied" | "accessdeniedexception" | "unauthorizedoperation" => {
            return AwsError::Denied(denied_action(stderr).unwrap_or_else(|| action.into()));
        }
        // SSO itself refuses: the profile has no access to the account.
        "forbiddenexception" if text.contains("getrolecredentials") => {
            return AwsError::Denied("sso:GetRoleCredentials".into());
        }
        "expiredtoken" | "expiredtokenexception" => return AwsError::Expired,
        "throttling"
        | "throttlingexception"
        | "limitexceededexception"
        | "toomanyrequestsexception"
        | "requestlimitexceeded" => return AwsError::Throttled,
        "serviceunavailable" | "internalfailure" | "internalerror" | "internalservererror" => {
            return AwsError::NoAnswer;
        }
        _ => {}
    }
    if is_sso_expired(stderr) {
        AwsError::Expired
    } else if [
        "could not connect to the endpoint",
        "timeout on endpoint url",
        "connection was closed",
    ]
    .iter()
    .any(|sign| text.contains(sign))
    {
        AwsError::NoAnswer
    } else {
        AwsError::Other(without_secrets(stderr))
    }
}

/// The action after "is not authorized to perform:".
fn denied_action(stderr: &str) -> Option<String> {
    let (_, rest) = stderr.split_once("not authorized to perform: ")?;
    let action: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || ":-*".contains(*c))
        .collect();
    action.contains(':').then_some(action)
}

/// The line of an error text that says what happened, with whatever may be an ARN, an account
/// id, a key or a token taken out.
fn without_secrets(stderr: &str) -> String {
    let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines
        .clone()
        .find(|l| l.contains("[ERROR]"))
        .or_else(|| lines.next_back())
        .unwrap_or("no error text");
    let line = line.strip_prefix("aws: [ERROR]: ").unwrap_or(line);
    let in_a_token = |c: char| c.is_ascii_alphanumeric() || "+/=_-".contains(c);
    let secret = |run: &str| {
        let digits = run.split(|c: char| !c.is_ascii_digit());
        digits.map(str::len).any(|n| n >= 12)
            || run.len() >= 40
            || (run.len() >= 16 && run.chars().any(|c| c.is_ascii_digit()))
    };
    let words: Vec<String> = line
        .split_whitespace()
        .map(|word| {
            if word.contains("arn:") {
                return "...".into();
            }
            word.split_inclusive(|c| !in_a_token(c))
                .map(|piece| {
                    let run = piece.trim_end_matches(|c| !in_a_token(c));
                    if secret(run) {
                        piece.replacen(run, "...", 1)
                    } else {
                        piece.to_string()
                    }
                })
                .collect()
        })
        .collect();
    words.join(" ").chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{CommandOutput, CommandRunner, CommandSpec, SystemRunner};
    use crate::Secret;
    use chrono::NaiveDate;
    use std::io::ErrorKind;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct Fake {
        calls: Mutex<Vec<CommandSpec>>,
        reply: Result<(i32, String, String), ErrorKind>,
    }

    impl CommandRunner for Fake {
        fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
            self.calls.lock().unwrap().push(spec.clone());
            let (code, stdout, stderr) = self.reply.clone().map_err(std::io::Error::from)?;
            Ok(CommandOutput {
                code: Some(code),
                stdout: Secret::new(stdout),
                stderr,
            })
        }
    }

    fn fake(reply: Result<(i32, &str, &str), ErrorKind>) -> (Arc<Fake>, AwsCli) {
        let fake = Arc::new(Fake {
            calls: Mutex::default(),
            reply: reply.map(|(c, o, e)| (c, o.into(), e.into())),
        });
        (fake.clone(), AwsCli::new(fake))
    }

    fn sso(name: &str, account: &str, region: Option<&str>, login: SsoLogin) -> SsoProfile {
        SsoProfile {
            name: name.into(),
            account_id: account.into(),
            region: region.map(Into::into),
            login,
        }
    }

    fn session(name: &str) -> SsoLogin {
        SsoLogin::Session(name.into())
    }

    fn names(config: &str) -> Vec<String> {
        sso_profiles(config).into_iter().map(|p| p.name).collect()
    }

    const KEYS: &str = "sso_session = corp\nsso_account_id = 111111111111\n";

    #[test]
    fn sso_profiles_in_both_forms_are_found() {
        let config = "\
# the owner's profiles
; another comment

[default]
sso_start_url=https://old.awsapps.com/start
sso_account_id   =   111111111111
sso_role_name = Read

[profile production]
  sso_session = corp
  # indented comment
  sso_account_id = 222222222222
  region=eu-west-1
  s3 =
    region = ap-south-1

[sso-session corp]
sso_start_url = https://corp.awsapps.com/start
sso_region = eu-west-1
";
        assert_eq!(
            sso_profiles(config),
            vec![
                sso(
                    "default",
                    "111111111111",
                    None,
                    SsoLogin::StartUrl("https://old.awsapps.com/start".into())
                ),
                sso(
                    "production",
                    "222222222222",
                    Some("eu-west-1"),
                    session("corp")
                ),
            ]
        );
    }

    #[test]
    fn profiles_with_a_role_or_keys_are_left_out() {
        for extra in [
            "role_arn = arn:aws:iam::111111111111:role/x",
            "aws_access_key_id = AKIAEXAMPLE",
            "aws_secret_access_key = example",
            "aws_session_token = example",
            "credential_process = /bin/false",
            "web_identity_token_file = /nowhere",
            "ROLE_ARN = arn:aws:iam::111111111111:role/x",
        ] {
            let config = format!("[profile p]\n{KEYS}{extra}\n");
            assert_eq!(names(&config), Vec::<String>::new(), "{extra}");
        }
        for config in [
            "[profile p]\nsso_session = corp\n",
            "[profile p]\nsso_account_id = 111111111111\n",
            "[profile p]\nregion = eu-west-1\n",
            "[sso-session p]\nsso_session = corp\nsso_account_id = 111111111111\n",
        ] {
            assert_eq!(names(config), Vec::<String>::new(), "{config}");
        }
    }

    /// Which headers name a profile was seen with `aws configure list-profiles` 2.36.2.
    #[test]
    fn a_profile_name_is_never_an_option() {
        let config = format!(
            "[profile \"my profile\"]\n{KEYS}[profile 'single q']\n{KEYS}\
             [profile un quoted]\n{KEYS}[profile -x]\n{KEYS}[profile \"-y\"]\n{KEYS}\
             [profile a\rb]\n{KEYS}[profile \"c\u{1b}d\"]\n{KEYS}[profile \"\"]\n{KEYS}"
        );
        assert_eq!(names(&config), ["my profile", "single q"]);

        let (fake, cli) = fake(Ok((0, r#"{"Account":"111111111111"}"#, "")));
        cli.identity("my profile").unwrap();
        let args = fake.calls.lock().unwrap()[0].args.clone();
        assert_eq!(args.iter().filter(|a| *a == "my profile").count(), 1);
        for bad in ["-x", "a\nb", ""] {
            assert!(matches!(cli.identity(bad), Err(AwsError::Other(_))));
            assert!(matches!(cli.firing("p", bad), Err(AwsError::Other(_))));
            assert!(matches!(
                cli.tags("p", "eu-west-1", bad),
                Err(AwsError::Other(_))
            ));
        }
        assert_eq!(fake.calls.lock().unwrap().len(), 1);
    }

    fn argv(call: &CommandSpec) -> Vec<&str> {
        call.args.iter().map(String::as_str).collect()
    }

    fn env<'a>(call: &'a CommandSpec, name: &str) -> Option<&'a str> {
        call.env_set
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.expose())
    }

    fn every_question(cli: &AwsCli) {
        cli.identity("prod").unwrap();
        cli.firing("prod", "eu-west-1").unwrap();
        cli.tags(
            "prod",
            "eu-west-1",
            "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:a b",
        )
        .unwrap();
        cli.anomalies("prod", NaiveDate::from_ymd_opt(2026, 1, 5).unwrap())
            .unwrap();
    }

    #[test]
    fn each_question_is_the_command_of_the_plan() {
        let answer = r#"{"Account":"111111111111"}"#;
        let (fake, cli) = fake(Ok((0, answer, "")));
        assert_eq!(cli.identity("prod").unwrap(), "111111111111");
        assert_eq!(cli.firing("prod", "eu-west-1").unwrap(), answer);
        fake.calls.lock().unwrap().clear();
        every_question(&cli);
        let calls = fake.calls.lock().unwrap().clone();
        let tail = |region| {
            [
                "--profile",
                "prod",
                "--region",
                region,
                "--output",
                "json",
                "--no-cli-pager",
            ]
        };
        let expected: [(&[&str], &str); 4] = [
            (&["sts", "get-caller-identity"], "us-east-1"),
            (
                &[
                    "cloudwatch",
                    "describe-alarms",
                    "--state-value",
                    "ALARM",
                    "--alarm-types",
                    "MetricAlarm",
                    "CompositeAlarm",
                    "LogAlarm",
                ],
                "eu-west-1",
            ),
            (
                &[
                    "cloudwatch",
                    "list-tags-for-resource",
                    "--resource-arn",
                    "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:a b",
                ],
                "eu-west-1",
            ),
            (
                &[
                    "ce",
                    "get-anomalies",
                    "--date-interval",
                    "StartDate=2026-01-05",
                    "--no-paginate",
                ],
                "us-east-1",
            ),
        ];
        assert_eq!(calls.len(), expected.len());
        for (i, (call, (question, region))) in calls.iter().zip(expected).enumerate() {
            assert_eq!(call.program, "aws");
            assert_eq!(argv(call), [question, &tail(region)[..]].concat());
            assert_eq!(call.timeout, Duration::from_secs(20));
            assert_eq!(env(call, "BROWSER"), Some("/usr/bin/false"));
            assert_eq!(env(call, "AWS_CLI_AUTO_PROMPT"), Some("off"));
            assert_eq!(env(call, "AWS_MAX_ATTEMPTS"), (i == 3).then_some("1"));
        }

        cli.version().unwrap_err();
        let call = fake.calls.lock().unwrap().last().unwrap().clone();
        assert_eq!(argv(&call), ["--version"]);
        assert_eq!(env(&call, "BROWSER"), Some("/usr/bin/false"));
    }

    #[test]
    fn variables_of_core_do_not_beat_the_profile() {
        let (fake, cli) = fake(Ok((0, r#"{"Account":"111111111111"}"#, "")));
        every_question(&cli);
        for call in fake.calls.lock().unwrap().iter() {
            let removed = |name: &str| {
                call.env_remove_prefixes
                    .iter()
                    .any(|p| name.starts_with(p.as_str()))
            };
            for name in [
                "AWS_ACCESS_KEY_ID",
                "AWS_SECRET_ACCESS_KEY",
                "AWS_SESSION_TOKEN",
                "AWS_SECURITY_TOKEN",
                "AWS_PROFILE",
                "AWS_DEFAULT_PROFILE",
                "AWS_ROLE_ARN",
                "AWS_WEB_IDENTITY_TOKEN_FILE",
            ] {
                assert!(removed(name), "{name}");
                assert!(env(call, name).is_none(), "{name}");
            }
            // Where the profiles are read from stays the owner's choice.
            assert!(!removed("AWS_CONFIG_FILE"));
            assert!(!call.args.iter().any(|a| a.contains("assume-role")));
        }
    }

    #[test]
    fn what_went_wrong_is_told_apart() {
        let denied = |action: &str| AwsError::Denied(action.into());
        let user = "User: arn:aws:sts::111111111111:assumed-role/AWSReservedSSO_Read_abc/a@b.c is not authorized to perform:";
        let error = |code: &str, rest: &str| {
            format!("\naws: [ERROR]: An error occurred ({code}) when calling the DescribeAlarms operation (reached max retries: 0): {rest}\n")
        };
        let table: Vec<(String, AwsError)> = vec![
            ("\naws: [ERROR]: Error loading SSO Token: Token for corp does not exist\n".into(), AwsError::Expired),
            ("Error when retrieving token from sso: Token has expired and refresh failed".into(), AwsError::Expired),
            ("The SSO session associated with this profile has expired or is otherwise invalid. To refresh this SSO session run aws sso login with the corresponding profile.".into(), AwsError::Expired),
            (error("ExpiredToken", "The security token included in the request is expired"), AwsError::Expired),
            (error("AccessDenied", &format!("{user} cloudwatch:DescribeAlarms because no identity-based policy allows it")), denied("cloudwatch:DescribeAlarms")),
            (error("AccessDeniedException", &format!("{user} ce:GetAnomalies on resource: arn:aws:ce:us-east-1:111111111111:/GetAnomalies with an explicit deny")), denied("ce:GetAnomalies")),
            (error("AccessDeniedException", "no"), denied("cloudwatch:DescribeAlarms")),
            ("aws: [ERROR]: An error occurred (ForbiddenException) when calling the GetRoleCredentials operation: No access".into(), denied("sso:GetRoleCredentials")),
            (error("ThrottlingException", "Rate exceeded"), AwsError::Throttled),
            (error("Throttling", "Rate exceeded"), AwsError::Throttled),
            (error("LimitExceededException", "slow down"), AwsError::Throttled),
            ("aws: [ERROR]: Could not connect to the endpoint URL: \"https://monitoring.eu-west-1.amazonaws.com/\"".into(), AwsError::NoAnswer),
            ("Connect timeout on endpoint URL: \"https://x\"".into(), AwsError::NoAnswer),
            ("Read timeout on endpoint URL: \"https://x\"".into(), AwsError::NoAnswer),
            (error("ServiceUnavailable", "try later"), AwsError::NoAnswer),
            ("usage: aws [options] <command>\n\nUnknown options: --no-cli-pager".into(), AwsError::OldCli),
        ];
        for (stderr, expected) in table {
            let (_, cli) = fake(Ok((254, "", &stderr)));
            assert_eq!(cli.firing("p", "eu-west-1"), Err(expected), "{stderr}");
        }

        let (_, cli) = fake(Err(ErrorKind::NotFound));
        assert_eq!(cli.identity("p"), Err(AwsError::Missing));
        assert_eq!(cli.version(), Err(AwsError::Missing));
        let (_, cli) = fake(Err(ErrorKind::TimedOut));
        assert_eq!(cli.identity("p"), Err(AwsError::NoAnswer));

        let token = "IQoJb3JpZ2luX2VjEXAMPLEtoken1234567890+/abc==";
        let stderr = format!(
            "aws: [ERROR]: An error occurred (ValidationError) for arn:aws:iam::111111111111:user/someone \
             account 222222222222 id=333333333333, key ASIAEXAMPLE123456789 token {token}"
        );
        let (_, cli) = fake(Ok((254, "", &stderr)));
        let Err(AwsError::Other(why)) = cli.identity("p") else {
            panic!("expected Other");
        };
        assert!(why.contains("ValidationError"), "{why}");
        for secret in [
            "111111111111",
            "222222222222",
            "333333333333",
            "someone",
            "ASIA",
            "IQoJ",
        ] {
            assert!(!why.contains(secret), "{why}");
            assert!(!AwsError::Other(why.clone()).to_string().contains(secret));
        }
    }

    #[test]
    fn an_answer_that_cannot_be_read_is_not_quoted() {
        let (_, cli) = fake(Ok((0, "111111111111 garbage", "")));
        let Err(AwsError::Other(why)) = cli.identity("p") else {
            panic!("expected Other");
        };
        assert!(!why.contains("111111111111"), "{why}");
    }

    #[test]
    fn the_major_version_is_read_from_either_output() {
        let v2 = "aws-cli/2.36.2 Python/3.14.6 Linux/7.0.0 exe/x86_64\n";
        let (_, cli) = fake(Ok((0, v2, "")));
        assert_eq!(cli.version(), Ok(2));
        let (_, cli) = fake(Ok((0, "", "aws-cli/1.18.69 Python/2.7\n")));
        assert_eq!(cli.version(), Ok(1));
    }

    #[test]
    fn it_can_be_shared_between_blocking_tasks() {
        fn shared<T: Send + Sync + Clone>() {}
        shared::<AwsCli>();
        let _ = AwsCli::new(Arc::new(SystemRunner));
    }
}
