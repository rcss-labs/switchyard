//! Databases among an agent's servers (`docs/api.md`, "Servers", "Databases"): the words, the
//! types, and the rules of `servers.save` that need no stored state.

use crate::servers::{refused, user_ok, FieldProblem, ServerInput, AUTH_PASSWORD, PROTOCOL_SSH};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_POSTGRES: &str = "postgres";
pub const PROTOCOL_MONGODB: &str = "mongodb";
/// What `Servers.database_protocols` offers. `PROTOCOLS` stays as it is, so that an older app
/// offers nothing it cannot fill in.
pub const DATABASE_PROTOCOLS: &[&str] = &[PROTOCOL_POSTGRES, PROTOCOL_MONGODB];

/// Postgres: a token of an AWS SSO profile is the password.
pub const AUTH_AWS_SSO: &str = "aws_sso";

/// `tls.mode`.
pub const TLS_PUBLIC: &str = "public";
pub const TLS_CA: &str = "ca";
pub const TLS_PINNED: &str = "pinned";
pub const TLS_NONE: &str = "none";

/// `servers.host_key.trust`.
pub const TRUST_AUTHORITY: &str = "authority";
pub const TRUST_NONE: &str = "none";

/// `ASKED x509-ca BASE64`: a certificate of the chosen authority.
pub const KEY_TYPE_X509_CA: &str = "x509-ca";

pub const PROBLEM_CAN_WRITE: &str = "can_write";
pub const PROBLEM_AWS_LOGIN: &str = "aws_login";
pub const PROBLEM_NO_TLS: &str = "no_tls";
pub const OUTCOME_AWS_LOGIN: &str = "aws_login";
pub const OUTCOME_NO_TLS: &str = "no_tls";
/// `servers.result.detail` with `no_tls`: the processor, or a `yard` built without TLS.
pub const DETAIL_CPU: &str = "cpu";
pub const DETAIL_BUILD: &str = "build";

/// The most bytes of a CA file.
pub const MAX_CA: usize = 512 * 1024;
/// Keeps the lines of `servers.host_key` well under the longest line of a host's link.
const MAX_CERTIFICATES: usize = 1000;
pub const MAX_SECONDS: u32 = 600;
pub const MAX_ROWS: u32 = 10_000;
pub const DEFAULT_SECONDS: u32 = 30;
pub const DEFAULT_ROWS: u32 = 500;
pub const MAX_HIDE: usize = 50;

/// `ServerInput.tls`.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct TlsInput {
    pub mode: String,
    /// The PEM text of the CA file. Left out on a change, the stored one stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca: Option<String>,
}

/// serde's own type errors quote the input, and a key pasted into the wrong place would come
/// back in the answer: these say only what was expected.
impl<'de> Deserialize<'de> for TlsInput {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        use serde_json::Value;
        let Value::Object(mut fields) = Value::deserialize(input)? else {
            return Err(D::Error::custom("tls must be an object"));
        };
        let Some(Value::String(mode)) = fields.remove("mode") else {
            return Err(D::Error::custom("tls.mode must be text"));
        };
        let ca = match fields.remove("ca") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text),
            Some(_) => return Err(D::Error::custom("tls.ca must be text")),
        };
        Ok(TlsInput { mode, ca })
    }
}

/// The text is not printed: a private key pasted by mistake must not reach a log.
impl std::fmt::Debug for TlsInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsInput")
            .field("mode", &self.mode)
            .field("ca_bytes", &self.ca.as_ref().map(String::len))
            .finish()
    }
}

/// `Server.tls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tls {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca: Option<CaPrint>,
}

/// What is shown of a stored CA file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaPrint {
    pub name: String,
    pub certificates: u32,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsLogin {
    pub profile: String,
    pub region: String,
}

/// Of one query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub seconds: u32,
    pub rows: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            seconds: DEFAULT_SECONDS,
            rows: DEFAULT_ROWS,
        }
    }
}

/// What the last check of the login found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub checked_at: DateTime<Utc>,
    pub reads_only: bool,
    #[serde(default)]
    pub findings: Vec<String>,
}

/// `servers.result.access`: what `yard` found. Core adds the time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessReport {
    pub reads_only: bool,
    #[serde(default)]
    pub findings: Vec<String>,
}

pub fn is_database(protocol: &str) -> bool {
    DATABASE_PROTOCOLS.contains(&protocol)
}

pub fn default_port(protocol: &str) -> Option<u16> {
    match protocol {
        PROTOCOL_POSTGRES => Some(5432),
        PROTOCOL_MONGODB => Some(27017),
        _ => None,
    }
}

/// Letters, digits and the given signs, 1 to `most` of them, not beginning with `-`.
fn one_word(text: &str, most: usize, signs: &str) -> bool {
    (1..=most).contains(&text.len())
        && !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || signs.contains(c))
}

/// Every rule of a database that needs no stored state. The name, address and port are checked
/// by `ServerInput::validate`, which calls this.
pub fn validate(input: &ServerInput) -> Result<(), FieldProblem> {
    let postgres = input.protocol == PROTOCOL_POSTGRES;
    match &input.user {
        Some(user) if user_ok(PROTOCOL_SSH, user) => {}
        _ => {
            return refused(
                "user",
                "A database needs a user name: at most 64 letters, digits, \".\", \"_\" or \
                 \"-\", not beginning with \"-\".",
            )
        }
    }
    let auth = input.auth.as_str();
    if !(auth == AUTH_PASSWORD || auth == AUTH_AWS_SSO && postgres) {
        return refused(
            "auth",
            "A database is signed in to with a password, Postgres also with an AWS login.",
        );
    }
    if input.key_file.is_some() {
        return refused("key_file", "A database takes no key file.");
    }
    match &input.database {
        Some(database) if !one_word(database, 63, "_-.$") => {
            return refused(
                "database",
                "The database name is at most 63 letters, digits, \"_\", \"-\", \".\" or \"$\", \
                 and does not begin with \"-\".",
            )
        }
        None if !postgres => return refused("database", "Name the database."),
        _ => {}
    }
    validate_tls(input)?;
    match &input.aws {
        None if auth == AUTH_AWS_SSO => {
            return refused("aws", "An AWS login needs a profile and a region.")
        }
        Some(_) if auth != AUTH_AWS_SSO => {
            return refused("aws", "A profile and a region go with \"AWS login\" only.")
        }
        Some(aws) if !one_word(&aws.profile, 64, "_-.") => {
            return refused(
                "aws",
                "The profile is at most 64 letters, digits, \"_\", \"-\" or \".\", and does not \
                 begin with \"-\".",
            )
        }
        Some(aws)
            if !one_word(&aws.region, 32, "-")
                || aws.region.chars().any(|c| c.is_ascii_uppercase()) =>
        {
            return refused("aws", "The region is written like eu-west-1.")
        }
        _ => {}
    }
    if input.limits.is_some_and(|l| {
        !(1..=MAX_SECONDS).contains(&l.seconds) || !(1..=MAX_ROWS).contains(&l.rows)
    }) {
        return refused(
            "limits",
            format!("The limits are 1 to {MAX_SECONDS} seconds and 1 to {MAX_ROWS} rows."),
        );
    }
    if input.hide.len() > MAX_HIDE || !input.hide.iter().all(|p| hide_pattern_ok(p)) {
        return refused(
            "hide",
            format!(
                "Hide at most {MAX_HIDE} column names of up to 64 letters, digits, \"_\", \
                 \"-\", \".\" or \"*\"."
            ),
        );
    }
    if input
        .through
        .as_deref()
        .is_some_and(|id| !one_word(id, 64, "-"))
    {
        return refused("through", "Choose an SSH server of this agent.");
    }
    Ok(())
}

fn hide_pattern_ok(pattern: &str) -> bool {
    (1..=64).contains(&pattern.len())
        && pattern
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.*".contains(c))
}

fn validate_tls(input: &ServerInput) -> Result<(), FieldProblem> {
    let Some(tls) = &input.tls else {
        return refused("tls", "Choose how the certificate is checked.");
    };
    let mode = tls.mode.as_str();
    if ![TLS_PUBLIC, TLS_CA, TLS_PINNED, TLS_NONE].contains(&mode) {
        return refused("tls", "The certificate is public, ca, pinned or none.");
    }
    if mode == TLS_NONE {
        if input.through.is_none() {
            return refused(
                "tls",
                "Without a certificate a database is reached through a server only.",
            );
        }
        if input.auth == AUTH_AWS_SSO {
            return refused("tls", "An AWS login needs a verified certificate.");
        }
    }
    if let Some(ca) = &tls.ca {
        if mode != TLS_CA {
            return refused("tls", "A CA file goes with \"A CA file\" only.");
        }
        if ca.len() > MAX_CA {
            return refused("tls", "The CA file is at most 512 KB.");
        }
        if let Err(problem) = pem_certificates(ca) {
            return refused("tls", problem);
        }
    }
    if input
        .ca_name
        .as_deref()
        .is_some_and(|name| name.len() > 255 || name.chars().any(char::is_control))
    {
        return refused("tls", "The CA file's name is at most 255 characters.");
    }
    Ok(())
}

/// The DER of every `CERTIFICATE` block of a PEM file; text between the blocks is skipped, any
/// other block is refused. The certificates are not parsed.
pub fn pem_certificates(text: &str) -> Result<Vec<Vec<u8>>, &'static str> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    const BROKEN: &str = "A certificate of this file cannot be read.";
    let mut certificates = Vec::new();
    let mut block: Option<String> = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        match &mut block {
            None if line == BEGIN => block = Some(String::new()),
            None if line.contains("-----BEGIN") || line.contains("-----END") => {
                return Err("The file holds something else than certificates.")
            }
            None => {}
            Some(base64) if line == END => {
                let der = base64::engine::general_purpose::STANDARD
                    .decode(base64.as_bytes())
                    .map_err(|_| BROKEN)?;
                if der.is_empty() {
                    return Err(BROKEN);
                }
                certificates.push(der);
                block = None;
            }
            Some(base64) => base64.push_str(line),
        }
    }
    if block.is_some() {
        return Err(BROKEN);
    }
    if certificates.len() > MAX_CERTIFICATES {
        return Err("The file holds too many certificates.");
    }
    if certificates.is_empty() {
        return Err("There is no certificate in this file.");
    }
    Ok(certificates)
}

/// Whether a column or field of this name is hidden: case ignored, `*` is any run of characters.
pub fn hides(patterns: &[String], column: &str) -> bool {
    let column: Vec<char> = column.to_lowercase().chars().collect();
    patterns.iter().any(|pattern| {
        let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
        glob(&pattern, &column)
    })
}

/// Goes back only to the last `*`, so that no pattern takes exponential time.
fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t, mut star) = (0, 0, None);
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(c) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    t = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::servers::*;
    use serde_json::{json, Value};

    const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n";

    /// A valid Postgres with the given fields replaced; `null` takes a field out.
    fn with(changes: Value) -> ServerInput {
        let mut server = json!({"name": "orders", "protocol": "postgres",
            "address": "orders.internal", "user": "agent_ro", "auth": "password",
            "tls": {"mode": "public"}});
        for (field, value) in changes.as_object().unwrap() {
            server[field] = value.clone();
        }
        server.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        serde_json::from_value(server).unwrap()
    }

    fn field_of(changes: Value) -> Option<&'static str> {
        with(changes).validate().err().map(|p| p.field)
    }

    #[test]
    fn a_database_reads_as_the_fixture() {
        let text = include_str!("../tests/fixtures/databases.json");
        let answer: Servers = serde_json::from_str(text).unwrap();
        let [_, orders, events, billing] = &answer.servers[..] else {
            panic!("four servers");
        };
        assert_eq!(orders.protocol, PROTOCOL_POSTGRES);
        assert_eq!(orders.tls.as_ref().unwrap().mode, TLS_CA);
        assert_eq!(
            orders
                .tls
                .as_ref()
                .unwrap()
                .ca
                .as_ref()
                .unwrap()
                .certificates,
            108
        );
        assert!(orders.through.is_some() && orders.access.as_ref().unwrap().reads_only);
        assert_eq!(events.protocol, PROTOCOL_MONGODB);
        assert_eq!(events.tls.as_ref().unwrap().mode, TLS_PINNED);
        assert_eq!(events.problem.as_ref().unwrap().kind, PROBLEM_CAN_WRITE);
        assert_eq!(events.access.as_ref().unwrap().findings.len(), 1);
        assert_eq!(billing.auth, AUTH_AWS_SSO);
        assert_eq!(billing.aws.as_ref().unwrap().region, "eu-west-1");
        assert_eq!(answer.database_protocols, DATABASE_PROTOCOLS);
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::from_str::<Value>(text).unwrap()
        );
    }

    #[test]
    fn a_database_needs_its_fields() {
        assert_eq!(field_of(json!({})), None);
        assert_eq!(
            field_of(json!({"protocol": "mongodb", "database": "events"})),
            None
        );
        let sso = json!({"profile": "admin", "region": "eu-west-1"});
        assert_eq!(field_of(json!({"auth": "aws_sso", "aws": sso})), None);
        let ca = |text: &str| json!({"tls": {"mode": "ca", "ca": text}});
        assert_eq!(field_of(ca(CERTIFICATE)), None);
        // Without a text the stored one stays; Core checks that there is one.
        assert_eq!(field_of(json!({"tls": {"mode": "ca"}})), None);
        assert_eq!(
            field_of(json!({"tls": {"mode": "none"}, "through": "a1"})),
            None
        );
        let key = "-----BEGIN PRIVATE KEY-----\nAQID\n-----END PRIVATE KEY-----\n";
        let long = format!(
            "{CERTIFICATE}{}",
            " ".repeat(MAX_CA + 1 - CERTIFICATE.len())
        );
        let patterns = vec!["a"; MAX_HIDE + 1];
        let refusals = [
            ("tls", json!({"tls": null})),
            ("tls", json!({"tls": {"mode": "trust"}})),
            ("user", json!({"user": null})),
            ("database", json!({"protocol": "mongodb"})),
            (
                "auth",
                json!({"protocol": "mongodb", "database": "d", "auth": "aws_sso",
                "aws": sso}),
            ),
            ("auth", json!({"auth": "key_file"})),
            ("auth", json!({"auth": "own"})),
            ("key_file", json!({"key_file": "/k"})),
            ("aws", json!({"auth": "aws_sso"})),
            ("aws", json!({"aws": sso})),
            ("tls", json!({"tls": {"mode": "none"}})),
            (
                "tls",
                json!({"tls": {"mode": "none"}, "through": "a1", "auth": "aws_sso",
                "aws": sso}),
            ),
            ("tls", ca("no certificate here")),
            ("tls", ca(&format!("{CERTIFICATE}{key}"))),
            ("tls", ca(&long)),
            ("tls", json!({"tls": {"mode": "public", "ca": CERTIFICATE}})),
            ("tls", json!({"ca_name": "a\nb"})),
            (
                "limits",
                json!({"limits": {"seconds": MAX_SECONDS + 1, "rows": 1}}),
            ),
            ("limits", json!({"limits": {"seconds": 1, "rows": 0}})),
            ("limits", json!({"limits": {"seconds": 0, "rows": 1}})),
            (
                "limits",
                json!({"limits": {"seconds": 1, "rows": MAX_ROWS + 1}}),
            ),
            ("database", json!({"database": "d".repeat(64)})),
            ("hide", json!({"hide": ["h".repeat(65)]})),
            ("hide", json!({"hide": patterns})),
        ];
        for (field, changes) in refusals {
            assert_eq!(field_of(changes.clone()), Some(field), "{changes}");
        }
    }

    #[test]
    fn nothing_of_a_database_becomes_an_option() {
        let aws = |profile: &str, region: &str| json!({"auth": "aws_sso", "aws": {"profile": profile, "region": region}});
        for (field, changes) in [
            ("database", json!({"database": "-x"})),
            ("database", json!({"database": "a b"})),
            ("aws", aws("--endpoint-url=x", "eu-west-1")),
            ("aws", aws("admin", "-r")),
            ("aws", aws("admin", "EU")),
            ("hide", json!({"hide": ["a\"b"]})),
            ("through", json!({"through": "-oProxyCommand=x"})),
            ("user", json!({"user": "-x"})),
            ("address", json!({"address": "-x"})),
        ] {
            assert_eq!(field_of(changes.clone()), Some(field), "{changes}");
        }
    }

    #[test]
    fn pem_certificates_are_found_and_counted() {
        assert_eq!(pem_certificates(CERTIFICATE).unwrap(), [vec![1, 2, 3]]);
        let three = format!("one\r\n{CERTIFICATE}two\n{CERTIFICATE}\n{CERTIFICATE}end");
        assert_eq!(pem_certificates(&three).unwrap().len(), 3);
        assert!(pem_certificates(&CERTIFICATE.repeat(MAX_CERTIFICATES + 1)).is_err());
        for broken in [
            "",
            "just words",
            "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----",
            "-----BEGIN CERTIFICATE-----\nAQID\n",
            "-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----",
            "-----END CERTIFICATE-----",
            "-----BEGIN RSA PRIVATE KEY-----\nAQID\n-----END RSA PRIVATE KEY-----",
        ] {
            assert!(pem_certificates(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn a_pattern_hides_by_name() {
        let hidden = |pattern: &str, column| hides(&[pattern.to_string()], column);
        for (pattern, column) in [
            ("email", "EMail"),
            ("*name*", "first_name"),
            ("*name*", "Name"),
            ("E*", "email"),
            ("a*b*c", "aXbYbZc"),
        ] {
            assert!(hidden(pattern, column), "{pattern} {column}");
        }
        for (pattern, column) in [("e", "email"), ("*name", "names"), ("a*b*c", "acb")] {
            assert!(!hidden(pattern, column), "{pattern} {column}");
        }
        assert!(!hides(&[], "email"));
    }

    #[test]
    fn a_database_has_its_port() {
        assert_eq!(default_port(PROTOCOL_POSTGRES), Some(5432));
        assert_eq!(default_port(PROTOCOL_MONGODB), Some(27017));
        assert_eq!(default_port("ssh"), None);
    }

    #[test]
    fn a_pasted_key_is_not_quoted_by_a_wrong_shape() {
        for tls in [
            json!("PRIVATE-BYTES"),
            json!({"mode": "ca", "ca": {"PRIVATE-BYTES": 1}}),
            json!({"mode": {"PRIVATE-BYTES": 1}}),
            json!({"ca": "PRIVATE-BYTES"}),
        ] {
            let error = serde_json::from_value::<TlsInput>(tls.clone()).unwrap_err();
            assert!(!error.to_string().contains("PRIVATE-BYTES"), "{error}");
        }
        let read = |tls| serde_json::from_value::<Option<TlsInput>>(tls).unwrap();
        assert_eq!(read(json!(null)), None);
        assert_eq!(
            read(json!({"mode": "ca", "ca": null})).map(|tls| (tls.mode, tls.ca)),
            Some(("ca".to_string(), None))
        );
    }

    #[test]
    fn a_pasted_key_is_not_printed() {
        let input = with(json!({"tls": {"mode": "ca", "ca": "PRIVATE-BYTES"}}));
        assert!(!format!("{input:?}").contains("PRIVATE-BYTES"));
    }
}
