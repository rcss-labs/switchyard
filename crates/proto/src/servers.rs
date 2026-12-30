//! The servers of an agent (`docs/api.md`, "Servers"): the wire types and the rules a server's
//! fields have to meet.
//!
//! Words such as `protocol` and `state` are plain strings with their known values beside them, so
//! that a word of a newer version is kept and not refused.

use crate::databases::{self, Access, AwsLogin, Limits, Tls, TlsInput};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const PROTOCOL_SSH: &str = "ssh";
pub const PROTOCOL_RDP: &str = "rdp";
/// What this version can do: `Servers.protocols`.
pub const PROTOCOLS: &[&str] = &[PROTOCOL_SSH, PROTOCOL_RDP];

pub const AUTH_PASSWORD: &str = "password";
pub const AUTH_KEY_FILE: &str = "key_file";
/// SSH: the configuration and ssh-agent of the agent's computer. RDP: the RDP program asks.
pub const AUTH_OWN: &str = "own";

pub const STATE_NEW: &str = "new";
pub const STATE_READY: &str = "ready";
pub const STATE_NEEDS_YOU: &str = "needs_you";
pub const STATE_UNREACHABLE: &str = "unreachable";

pub const HOST_KEY_NONE: &str = "none";
pub const HOST_KEY_OFFERED: &str = "offered";
pub const HOST_KEY_ACCEPTED: &str = "accepted";
pub const HOST_KEY_CHANGED: &str = "changed";

/// `KeyPrint.key_type` of an RDP server's certificate.
pub const KEY_TYPE_X509: &str = "x509";

pub const PROBLEM_HOST_KEY_NEW: &str = "host_key_new";
pub const PROBLEM_HOST_KEY_CHANGED: &str = "host_key_changed";
pub const PROBLEM_REFUSED: &str = "refused";
pub const PROBLEM_PASSPHRASE: &str = "passphrase";
pub const PROBLEM_KEY_FILE: &str = "key_file";
pub const PROBLEM_UNREACHABLE: &str = "unreachable";
pub const PROBLEM_NO_PROGRAM: &str = "no_program";
pub const PROBLEM_OLD_PROGRAM: &str = "old_program";
pub const PROBLEM_FAILED: &str = "failed";
/// The server answered and no login was tried. The only problem of a `new` server.
pub const PROBLEM_REACHED: &str = "reached";

pub const OUTCOME_OK: &str = "ok";
pub const OUTCOME_REFUSED: &str = "refused";
pub const OUTCOME_HOST_KEY: &str = "host_key";
pub const OUTCOME_UNREACHABLE: &str = "unreachable";
pub const OUTCOME_KEY_FILE: &str = "key_file";
pub const OUTCOME_NO_PROGRAM: &str = "no_program";
pub const OUTCOME_OLD_PROGRAM: &str = "old_program";
pub const OUTCOME_FAILED: &str = "failed";
/// The accepted key was shown, and the login was not tried.
pub const OUTCOME_REACHED: &str = "reached";

/// `servers.result.detail` with `unreachable`.
pub const DETAIL_REFUSED: &str = "refused";
pub const DETAIL_TIMEOUT: &str = "timeout";
pub const DETAIL_NAME: &str = "name";
/// `servers.result.detail` with `key_file`.
pub const DETAIL_MISSING: &str = "missing";
pub const DETAIL_OPEN: &str = "open";

/// The most servers one agent has.
pub const MAX_SERVERS: usize = 20;
/// The most connections saved in Settings.
pub const MAX_SAVED_SERVERS: usize = 100;
/// Where a session id goes, for the connections saved in Settings: in the environment of the
/// `yard` of a "Try", and as the first part of their key store entries. No session has this id.
pub const SAVED_OWNER: &str = "saved";
/// In bytes.
pub const MAX_SECRET: usize = 8192;

/// The answer of `servers.list` and of every method that changes the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Servers {
    /// In the order they were added.
    pub servers: Vec<Server>,
    pub protocols: Vec<String>,
    /// Where the agent runs: "this computer" or the host's name.
    pub computer: String,
    /// The key store's name, for the form.
    pub secret_store: String,
    pub usable: bool,
    /// Why nothing can be tried or used now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Only when the agent's host is too old for servers: the exact command that updates it,
    /// for the owner to run. Apps show this text and make none of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_program: Option<RdpProgram>,
    /// Empty where no database can be used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub database_protocols: Vec<String>,
    /// For each database protocol, how to make a login that can only read.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub database_howto: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub auth: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    /// A password or passphrase is stored. The value is not here.
    pub has_secret: bool,
    pub host_key: HostKey,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<ServerProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_at: Option<DateTime<Utc>>,
    pub revision: u64,
    // The fields of a database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<Tls>,
    /// The id of the SSH server it is reached through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws: Option<AwsLogin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<Access>,
    /// In `servers.list` only: it is saved in Settings and lent to this agent, and is changed
    /// there. Never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub saved: bool,
}

/// What `servers.save` takes of a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInput {
    /// Absent: a new server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub protocol: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub auth: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    // The fields of a database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<TlsInput>,
    /// The CA file's name, shown with its print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws: Option<AwsLogin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKey {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<KeyPrint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offered: Option<KeyPrint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPrint {
    pub key_type: String,
    /// As the programs show it.
    pub fingerprint: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProblem {
    pub kind: String,
    /// A sentence an app shows as it is.
    pub text: String,
}

/// The RDP program on Core's computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RdpProgram {
    pub name: String,
    /// False: that program asks for the password itself.
    pub takes_password: bool,
}

/// The answer of `servers.result`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerResult {
    /// The attempt of this result already had an `ok`: the login itself worked.
    pub logged_in: bool,
}

/// The sentence for an address that holds a user name, a port or a scheme.
pub const ADDRESS_IN_PARTS: &str = "Put the user name and the port into their own fields.";

/// Why `servers.save` refuses a server: the field an app shows the sentence beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldProblem {
    pub field: &'static str,
    pub message: String,
}

pub(crate) fn refused(field: &'static str, message: impl Into<String>) -> Result<(), FieldProblem> {
    Err(FieldProblem {
        field,
        message: message.into(),
    })
}

fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

pub fn name_ok(name: &str) -> bool {
    name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(plain)
}

/// What is wrong with an address, if anything.
pub fn address_problem(address: &str) -> Option<&'static str> {
    let host_and_port = address
        .split_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()));
    if address.contains('@') || address.contains("://") || host_and_port {
        return Some(ADDRESS_IN_PARTS);
    }
    let fits = (1..=253).contains(&address.len())
        && !address.starts_with('-')
        && address.chars().all(|c| plain(c) || matches!(c, ':' | '%'));
    (!fits).then_some("The address is a host name or an IP address of at most 253 characters.")
}

/// `protocol` decides whether a domain may be part of it (`DOMAIN\name`, `name@domain`).
pub fn user_ok(protocol: &str, user: &str) -> bool {
    let domain_signs = user.chars().filter(|c| matches!(c, '\\' | '@')).count();
    let most_signs = usize::from(protocol == PROTOCOL_RDP);
    (1..=64).contains(&user.len())
        && !user.starts_with('-')
        && domain_signs <= most_signs
        && user.chars().all(|c| plain(c) || matches!(c, '\\' | '@'))
}

/// A full path or one below the home folder, without `%` and `${`: `ssh` expands those in `-i`
/// and would open another file than the one that was checked.
pub fn key_file_ok(path: &str) -> bool {
    path.len() <= 1024
        && (path.starts_with('/') || path.starts_with("~/"))
        && !path.chars().any(char::is_control)
        && !path.contains('%')
        && !path.contains("${")
}

impl ServerInput {
    /// Every rule of `servers.save` that needs no stored state.
    pub fn validate(&self) -> Result<(), FieldProblem> {
        if !name_ok(&self.name) {
            return refused(
                "name",
                "The name is 1 to 40 letters, digits, \"-\", \"_\" or \".\", and begins with \
                 a letter or digit.",
            );
        }
        let database = databases::is_database(&self.protocol);
        if !database && !PROTOCOLS.contains(&self.protocol.as_str()) {
            return refused("protocol", "The protocol is ssh or rdp.");
        }
        if let Some(problem) = address_problem(&self.address) {
            return refused("address", problem);
        }
        if self.port == Some(0) {
            return refused("port", "The port is 1 to 65535.");
        }
        if database {
            return databases::validate(self);
        }
        self.no_database_field()?;
        if self
            .user
            .as_deref()
            .is_some_and(|user| !user_ok(&self.protocol, user))
        {
            return refused(
                "user",
                "The user name is at most 64 letters, digits, \".\", \"_\" or \"-\", and does \
                 not begin with \"-\".",
            );
        }
        let auth = self.auth.as_str();
        let auth_fits = match auth {
            AUTH_PASSWORD | AUTH_OWN => true,
            AUTH_KEY_FILE => self.protocol == PROTOCOL_SSH,
            _ => false,
        };
        if !auth_fits {
            return refused(
                "auth",
                format!(
                    "This way of signing in (auth) is not one of {}.",
                    self.protocol
                ),
            );
        }
        match &self.key_file {
            Some(path) if auth == AUTH_KEY_FILE && key_file_ok(path) => Ok(()),
            None if auth != AUTH_KEY_FILE => Ok(()),
            Some(_) if auth != AUTH_KEY_FILE => {
                refused("key_file", "A key file goes with \"Key file\" only.")
            }
            _ => refused(
                "key_file",
                "The key file is a full path or one that begins with ~/, without % and ${.",
            ),
        }
    }

    fn no_database_field(&self) -> Result<(), FieldProblem> {
        let given = [
            ("database", self.database.is_some()),
            ("tls", self.tls.is_some() || self.ca_name.is_some()),
            ("through", self.through.is_some()),
            ("aws", self.aws.is_some()),
            ("limits", self.limits.is_some()),
            ("hide", !self.hide.is_empty()),
        ];
        match given.into_iter().find(|(_, given)| *given) {
            Some((field, _)) => refused(field, "Only a database has this."),
            None => Ok(()),
        }
    }
}

/// Where FreeRDP is looked for. It is given the password, so a folder that any program can put
/// on the `PATH` does not count. `yard` starts it, and Core says whether there is one.
pub fn freerdp_folders(macos: bool) -> Vec<PathBuf> {
    let folders: [&str; 3] = match macos {
        true => ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"],
        false => ["/usr/bin", "/usr/local/bin", "/run/current-system/sw/bin"],
    };
    folders.map(PathBuf::from).into()
}

/// Owned by root or by the user, and writable by nobody else: not by others, and by a group only
/// by root's, or the administrators' of a Mac (Homebrew).
fn owners_only(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    let administrators = |gid| gid == 0 || (cfg!(target_os = "macos") && gid == 80);
    // SAFETY: geteuid has no preconditions.
    let user = unsafe { libc::geteuid() };
    (meta.uid() == 0 || meta.uid() == user)
        && meta.mode() & 0o002 == 0
        && (meta.mode() & 0o020 == 0 || administrators(meta.gid()))
}

/// Whether no other user can have put this program there: the file, its folder, and where a
/// link leads to.
pub fn unchangeable_program(program: &Path) -> bool {
    let Ok(real) = program.canonicalize() else {
        return false;
    };
    let folders = [program.parent(), real.parent()];
    owners_only(&real) && folders.into_iter().all(|f| f.is_some_and(owners_only))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn input(value: Value) -> ServerInput {
        serde_json::from_value(value).unwrap()
    }

    /// A valid server with one field replaced.
    fn with(protocol: &str, field: &str, value: Value) -> ServerInput {
        let mut server = json!({"name": "db1", "protocol": protocol, "address": "db1.internal",
            "auth": "password"});
        server[field] = value;
        input(server)
    }

    #[test]
    fn a_servers_answer_reads_as_the_fixture() {
        let text = include_str!("../tests/fixtures/servers.json");
        let answer: Servers = serde_json::from_str(text).unwrap();
        let seen: Vec<(&str, &str, &str, &str)> = answer
            .servers
            .iter()
            .map(|s| {
                (
                    s.protocol.as_str(),
                    s.auth.as_str(),
                    s.state.as_str(),
                    s.host_key.state.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (PROTOCOL_SSH, AUTH_PASSWORD, STATE_READY, HOST_KEY_ACCEPTED),
                (
                    PROTOCOL_SSH,
                    AUTH_KEY_FILE,
                    STATE_NEEDS_YOU,
                    HOST_KEY_OFFERED
                ),
                (PROTOCOL_SSH, AUTH_OWN, STATE_NEEDS_YOU, HOST_KEY_CHANGED),
                (PROTOCOL_RDP, AUTH_PASSWORD, STATE_NEW, HOST_KEY_ACCEPTED),
                ("winrm", AUTH_PASSWORD, STATE_NEW, HOST_KEY_NONE),
            ]
        );
        assert_eq!(answer.servers[1].port, Some(2222));
        assert_eq!(
            answer.servers[1].problem.as_ref().unwrap().kind,
            PROBLEM_HOST_KEY_NEW
        );
        assert_eq!(
            answer.servers[3]
                .host_key
                .accepted
                .as_ref()
                .unwrap()
                .key_type,
            KEY_TYPE_X509
        );
        assert_eq!(answer.protocols, PROTOCOLS);
        assert!(answer.rdp_program.as_ref().unwrap().takes_password);
        // Nothing of it is lost or added on the way back.
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::from_str::<Value>(text).unwrap()
        );
    }

    #[test]
    fn a_word_of_a_newer_version_is_kept() {
        let wire = json!({"id": "s", "name": "n", "protocol": "p9", "address": "a", "auth": "token",
            "has_secret": false, "host_key": {"state": "pinned"}, "state": "asleep",
            "problem": {"kind": "moon", "text": "Wait."}, "revision": 1});
        let server: Server = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            (server.protocol.as_str(), server.state.as_str()),
            ("p9", "asleep")
        );
        assert_eq!(serde_json::to_value(&server).unwrap(), wire);
    }

    #[test]
    fn a_name_is_letters_digits_and_three_signs() {
        for name in ["db1", "a.b-c_d", "9", &"a".repeat(40)] {
            assert!(name_ok(name), "{name}");
        }
        for name in [
            "",
            &"a".repeat(41),
            "-x",
            ".x",
            "_x",
            "a b",
            "a/b",
            "ä",
            "a\nb",
        ] {
            assert!(!name_ok(name), "{name:?}");
            assert!(
                with("ssh", "name", json!(name)).validate().is_err(),
                "{name:?}"
            );
        }
    }

    #[test]
    fn an_address_is_never_an_option_or_a_pair() {
        let long = "a".repeat(254);
        for address in [
            "-oProxyCommand=x",
            "-x",
            "user@host",
            "host:22",
            "ssh://h",
            "a b",
            "a\nb",
            "",
            &long,
        ] {
            let server = with("ssh", "address", json!(address));
            assert!(server.validate().is_err(), "{address:?}");
        }
        for address in ["user@host", "host:22", "ssh://h"] {
            assert_eq!(
                address_problem(address),
                Some(ADDRESS_IN_PARTS),
                "{address}"
            );
        }
        for address in [
            "::1",
            "fe80::1%eth0",
            "2001:db8::17",
            "db.internal",
            "bastion_alias",
            "192.0.2.17",
            &"a".repeat(253),
        ] {
            let server = with("ssh", "address", json!(address));
            assert_eq!(server.validate(), Ok(()), "{address}");
        }
        assert!(with("ssh", "port", json!(0)).validate().is_err());
        assert_eq!(with("ssh", "port", json!(65535)).validate(), Ok(()));
    }

    #[test]
    fn a_user_and_a_key_file_are_one_plain_argument() {
        let longest = "u".repeat(64);
        for user in ["root", "a.b-c_d", &longest] {
            assert_eq!(
                with("ssh", "user", json!(user)).validate(),
                Ok(()),
                "{user}"
            );
        }
        for user in [
            "",
            "-l root",
            "-x",
            "a b",
            "a\nb",
            "a@b",
            "a\\b",
            &"u".repeat(65),
        ] {
            assert!(
                with("ssh", "user", json!(user)).validate().is_err(),
                "{user:?}"
            );
        }
        for user in ["CORP\\pavel", "pavel@corp.example"] {
            assert_eq!(
                with("rdp", "user", json!(user)).validate(),
                Ok(()),
                "{user}"
            );
        }
        for user in ["a\\b\\c", "a@b@c", "a\\b@c", "-d\\u"] {
            assert!(
                with("rdp", "user", json!(user)).validate().is_err(),
                "{user:?}"
            );
        }
        let key = |path: &str| {
            input(
                json!({"name": "n", "protocol": "ssh", "address": "h", "auth": "key_file",
                "key_file": path}),
            )
            .validate()
        };
        for path in [
            "/k",
            "~/.ssh/id deploy",
            "/k$HOME",
            &format!("/{}", "k".repeat(1023)),
        ] {
            assert_eq!(key(path), Ok(()), "{path}");
        }
        for path in [
            "-i",
            "-F/x",
            "k",
            "~",
            "~other/k",
            "",
            "/a\nb",
            "~/%d/k",
            "/k%",
            "/${HOME}/k",
            &format!("/{}", "k".repeat(1024)),
        ] {
            assert!(key(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn auth_must_fit_the_protocol() {
        for (protocol, auth, fits) in [
            ("ssh", "password", true),
            ("ssh", "own", true),
            ("rdp", "password", true),
            ("rdp", "own", true),
            ("rdp", "key_file", false),
            ("ssh", "token", false),
            ("winrm", "password", false),
        ] {
            let checked = with(protocol, "auth", json!(auth)).validate();
            assert_eq!(checked.is_ok(), fits, "{protocol} {auth}");
        }
        // A key file goes with "key_file" and with nothing else.
        assert!(with("ssh", "auth", json!("key_file")).validate().is_err());
        assert!(with("ssh", "key_file", json!("/k")).validate().is_err());
    }

    #[test]
    fn an_older_list_reads_without_the_new_fields() {
        let text = include_str!("../tests/fixtures/servers.json");
        let answer: Servers = serde_json::from_str(text).unwrap();
        assert!(answer.database_protocols.is_empty() && answer.database_howto.is_empty());
        assert!(answer
            .servers
            .iter()
            .all(|s| s.tls.is_none() && s.hide.is_empty()));
        let written = serde_json::to_string(&answer).unwrap();
        for absent in ["\"hide\"", "\"database", "\"tls\"", "\"access\"", "null"] {
            assert!(!written.contains(absent), "{absent}");
        }
    }

    #[test]
    fn a_server_takes_no_database_field() {
        for (protocol, field, value, named) in [
            ("ssh", "tls", json!({"mode": "public"}), "tls"),
            ("ssh", "ca_name", json!("a.pem"), "tls"),
            ("ssh", "database", json!("d"), "database"),
            ("ssh", "through", json!("a1"), "through"),
            ("ssh", "aws", json!({"profile": "p", "region": "r"}), "aws"),
            ("rdp", "limits", json!({"seconds": 1, "rows": 1}), "limits"),
            ("rdp", "hide", json!(["a"]), "hide"),
        ] {
            let refused = with(protocol, field, value).validate().unwrap_err();
            assert_eq!(refused.field, named, "{protocol} {field}");
        }
    }
}
