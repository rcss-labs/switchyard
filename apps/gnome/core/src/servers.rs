//! "Servers" of an agent (docs/api.md, "Servers"): the words of the panel, the rules of its form
//! and what is kept of the list. A password is never kept here: it goes from the field into the
//! parameters of `servers.save`.

use crate::secret::Secret;
use crate::RpcResult;
use chrono::{DateTime, Local, Utc};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use switchyard_proto::databases::{Limits, MAX_ROWS, MAX_SECONDS};
use switchyard_proto::*;

pub const REACHES: &str = "This agent reaches them by name: yard connect NAME";
pub const NONE_YET: &str = "No servers";
pub const NONE_YET_HELP: &str =
    "Add a server, and this agent reaches it by its name, without seeing the password.";
pub const NONE_FINISHED: &str = "This agent was given none.";
pub const RUN_HERE: &str = "Run this on this computer:";
pub const ADD: &str = "Add server";
pub const NO_RDP_PROGRAM: &str = "No RDP program was found. Install FreeRDP.";
pub const INSTALL_RDP: &str = "sudo apt install freerdp3-x11";
pub const COMPARE_KEY: &str = "Compare it with the key on the server, then accept it.";
pub const COMPARE_CERTIFICATE: &str =
    "Compare it with the certificate on the server, then accept it.";

/// What the app keeps of the list of the agent that is looked at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// The agent whose panel is on screen.
    pub shown: Option<String>,
    of: Option<String>,
    list: Option<Arc<Servers>>,
    pub error: Option<String>,
    /// The number of the question the list answers.
    at: u64,
    /// Agent and server of the tries that have not answered.
    trying: BTreeSet<(String, String)>,
    /// Agent and server of what else is under way: one request for a server at a time.
    held: BTreeSet<(String, String)>,
}

impl Part {
    /// True when another agent is shown now and its list has to be read.
    pub fn show(&mut self, session: Option<String>) -> bool {
        let changed = self.shown != session;
        self.shown = session;
        if self.shown.is_some() && self.of != self.shown {
            self.of = None;
            self.list = None;
            self.error = None;
        }
        changed && self.shown.is_some()
    }

    /// The list of `session`, when it is the one that was read.
    pub fn list(&self, session: &str) -> Option<&Arc<Servers>> {
        self.list
            .as_ref()
            .filter(|_| self.of.as_deref() == Some(session))
    }

    /// An answer to question number `ticket`: an older one does not win over a newer one, and
    /// one about an agent that is not shown is dropped. False when a newer one overtook it.
    pub fn take(&mut self, ticket: u64, session: &str, result: RpcResult<Servers>) -> bool {
        if self.shown.as_deref() != Some(session) {
            return true;
        }
        if ticket <= self.at {
            return false;
        }
        self.at = ticket;
        match result {
            Ok(list) => {
                self.of = Some(session.to_string());
                self.list = Some(Arc::new(list));
                self.error = None;
            }
            Err(e) => self.error = Some(e.user_message()),
        }
        true
    }

    pub fn is_trying(&self, session: &str, id: &str) -> bool {
        self.trying.contains(&(session.to_string(), id.to_string()))
    }

    pub fn set_trying(&mut self, session: &str, id: &str, on: bool) {
        set(&mut self.trying, session, id, on);
    }

    /// Something is under way for this server, a try or another request.
    pub fn is_busy(&self, session: &str, id: &str) -> bool {
        let key = (session.to_string(), id.to_string());
        self.trying.contains(&key) || self.held.contains(&key)
    }

    pub fn set_held(&mut self, session: &str, id: &str, on: bool) {
        set(&mut self.held, session, id, on);
    }
}

fn set(of: &mut BTreeSet<(String, String)>, session: &str, id: &str, on: bool) {
    let key = (session.to_string(), id.to_string());
    if on {
        of.insert(key);
    } else {
        of.remove(&key);
    }
}

/// The protocols the form offers: what both this Core and this app know.
pub fn offered_protocols(list: &Servers) -> Vec<String> {
    let known = list.protocols.iter().filter(|p| known_protocol(p));
    known.cloned().collect()
}

/// Whether a server can be tried and opened.
pub fn usable_protocol(list: &Servers, protocol: &str) -> bool {
    offered_protocols(list).iter().any(|p| p == protocol)
}

/// Whether this app knows the protocol.
pub fn known_protocol(protocol: &str) -> bool {
    PROTOCOLS.contains(&protocol)
}

pub fn protocol_word(protocol: &str) -> String {
    match protocol {
        PROTOCOL_SSH => "SSH".into(),
        PROTOCOL_RDP => "RDP".into(),
        other => crate::copies::visible(other),
    }
}

/// `user@address`, and the port when one is set.
pub fn target(server: &Server) -> String {
    let mut words = match &server.user {
        Some(user) => format!("{user}@{}", server.address),
        None => server.address.clone(),
    };
    if let Some(port) = server.port {
        words.push_str(&format!(", port {port}"));
    }
    crate::copies::visible(&words)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Quiet,
    Good,
    /// Waits for the owner.
    Attention,
    /// Red: a key that changed.
    Problem,
}

fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    match at.date_naive() == now.date_naive() {
        true => at.format("%H:%M").to_string(),
        false => at.format("%-d %b %H:%M").to_string(),
    }
}

/// RDP servers and databases show a certificate where SSH shows a key.
fn has_certificate(protocol: &str) -> bool {
    protocol == PROTOCOL_RDP || is_database(protocol)
}

/// The word at the top right of a row.
pub fn state_words(server: &Server, trying: bool, now: DateTime<Utc>) -> (String, Tone) {
    if trying {
        return ("Trying\u{2026}".into(), Tone::Quiet);
    }
    if server.host_key.state == HOST_KEY_CHANGED {
        let what = match has_certificate(&server.protocol) {
            true => "Certificate changed",
            false => "Key changed",
        };
        return (what.into(), Tone::Problem);
    }
    let reached = |p: &ServerProblem| p.kind == PROBLEM_KIND_REACHED;
    match server.state.as_str() {
        STATE_NEW if server.problem.as_ref().is_some_and(reached) => {
            let words = match server.worked_at {
                Some(at) => format!("Answers \u{b7} {}", when(at, now)),
                None => "Answers".into(),
            };
            (words, Tone::Quiet)
        }
        STATE_NEW => ("Not tried yet".into(), Tone::Quiet),
        STATE_READY => match server.worked_at {
            Some(at) => (format!("Ready \u{b7} {}", when(at, now)), Tone::Good),
            None => ("Ready".into(), Tone::Good),
        },
        STATE_NEEDS_YOU => ("Needs you".into(), Tone::Attention),
        STATE_UNREACHABLE => ("Not reachable".into(), Tone::Attention),
        other => (crate::copies::visible(other), Tone::Quiet),
    }
}

/// A server that answers, whose password was not tried: nothing is wrong.
const PROBLEM_KIND_REACHED: &str = "reached";

/// The sentence under the target, in Core's words.
pub fn problem_words(server: &Server) -> Option<(String, Tone)> {
    let problem = server.problem.as_ref()?;
    let tone = match (server.host_key.state.as_str(), problem.kind.as_str()) {
        (HOST_KEY_CHANGED, _) => Tone::Problem,
        (_, PROBLEM_KIND_REACHED) => Tone::Quiet,
        _ => Tone::Plain,
    };
    Some((crate::copies::visible(&problem.text), tone))
}

fn key_type_word(key_type: &str) -> String {
    match key_type {
        "ssh-ed25519" => "ED25519".into(),
        "ssh-rsa" => "RSA".into(),
        KEY_TYPE_X509 => "Certificate".into(),
        other if other.starts_with("ecdsa-") => "ECDSA".into(),
        other => crate::copies::visible(other),
    }
}

/// One key or certificate as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Print {
    /// "Accepted before", "The server shows now" or "The server shows".
    pub label: &'static str,
    pub key_type: String,
    /// Whole, never cut.
    pub fingerprint: String,
}

impl Print {
    /// "Accepted before · ED25519", the line above the fingerprint.
    pub fn head(&self) -> String {
        format!("{} \u{b7} {}", self.label, self.key_type)
    }
}

/// A key or certificate that waits for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyToAccept {
    pub prints: Vec<Print>,
    pub help: &'static str,
    pub button: &'static str,
    /// What `servers.accept_key` is sent: the fingerprint that is shown as offered.
    pub fingerprint: String,
}

pub fn key_to_accept(server: &Server) -> Option<KeyToAccept> {
    let key = &server.host_key;
    let changed = match key.state.as_str() {
        HOST_KEY_OFFERED => false,
        HOST_KEY_CHANGED => true,
        _ => return None,
    };
    let offered = key.offered.as_ref()?;
    let print = |label, key: &KeyPrint| Print {
        label,
        key_type: key_type_word(&key.key_type),
        fingerprint: crate::copies::visible(&key.fingerprint),
    };
    let prints = match (changed, &key.accepted) {
        (false, _) => vec![print("The server shows", offered)],
        (true, Some(accepted)) => vec![
            print("Accepted before", accepted),
            print("The server shows now", offered),
        ],
        (true, None) => vec![print("The server shows now", offered)],
    };
    let certificate = has_certificate(&server.protocol);
    Some(KeyToAccept {
        prints,
        help: match certificate {
            true => COMPARE_CERTIFICATE,
            false => COMPARE_KEY,
        },
        button: match (certificate, changed) {
            (false, false) => "Accept key",
            (false, true) => "Accept the new key",
            (true, false) => "Accept certificate",
            (true, true) => "Accept the new certificate",
        },
        fingerprint: offered.fingerprint.clone(),
    })
}

/// What is asked before a changed key is accepted: the heading, the sentence, and each
/// fingerprint under its line.
pub fn accept_question(
    server: &Server,
    key: &KeyToAccept,
) -> (String, String, Vec<(String, String)>) {
    let name = crate::copies::visible(&server.name);
    let what = match has_certificate(&server.protocol) {
        true => "certificate",
        false => "key",
    };
    let body = format!(
        "{name} no longer shows what you accepted. That is so after it was set up anew, \
         and also when another machine answers in its place."
    );
    let prints = key.prints.iter().map(|print| {
        let head = match print.label {
            "The server shows now" => format!("Shown now \u{b7} {}", print.key_type),
            _ => print.head(),
        };
        (head, print.fingerprint.clone())
    });
    (format!("Accept the new {what}?"), body, prints.collect())
}

pub const SAVED_INTRO: &str = "Servers and databases that routines can be given. A password stays \
     until the connection is deleted or its password is forgotten.";
pub const SAVED_NONE: &str = "No connections";
pub const SAVED_NONE_HELP: &str = "Add a server or a database, and choose it in a routine.";

/// The question before a saved connection goes: it names the routines that use it.
pub fn saved_remove_question(server: &Server, used_by: &[String]) -> String {
    let mut words = remove_question(server);
    if !used_by.is_empty() {
        let what = if used_by.len() == 1 {
            "routine"
        } else {
            "routines"
        };
        words.push_str(&format!(
            " Used by the {what} {}: the next run needs you.",
            used_by.join(", ")
        ));
    }
    words
}

/// "Remove db1? Its password is deleted."
pub fn remove_question(server: &Server) -> String {
    let name = crate::copies::visible(&server.name);
    match server.has_secret {
        false => format!("Remove {name}?"),
        true if server.auth == AUTH_KEY_FILE => {
            format!("Remove {name}? Its passphrase is deleted.")
        }
        true => format!("Remove {name}? Its password is deleted."),
    }
}

// ----- the form -----

/// The ways of signing in of a protocol, as the form offers them.
pub fn auths(protocol: &str) -> &'static [(&'static str, &'static str)] {
    match protocol {
        PROTOCOL_RDP => &[
            (AUTH_PASSWORD, "Password"),
            (AUTH_OWN, "The RDP program asks"),
        ],
        _ => &[
            (AUTH_PASSWORD, "Password"),
            (AUTH_KEY_FILE, "Key file"),
            (AUTH_OWN, "My own SSH setup"),
        ],
    }
}

fn takes_secret(auth: &str) -> bool {
    matches!(auth, AUTH_PASSWORD | AUTH_KEY_FILE)
}

pub fn address_help(protocol: &str) -> &'static str {
    match protocol {
        PROTOCOL_RDP => "A host name or an IP address.",
        _ => "A host name, an IP address, or a Host of your SSH configuration.",
    }
}

pub fn port_help(protocol: &str) -> &'static str {
    match protocol {
        PROTOCOL_RDP => "Empty: 3389",
        _ => "Empty: 22, or what your SSH configuration says.",
    }
}

pub fn user_help(protocol: &str) -> &'static str {
    match protocol {
        PROTOCOL_RDP => "May be DOMAIN\\name.",
        _ => "Empty: what your SSH configuration says, else your own.",
    }
}

/// A field of the form, as `data.field` of a refusal of `servers.save` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Protocol,
    Address,
    Port,
    User,
    Auth,
    KeyFile,
    Secret,
}

impl Field {
    pub const ALL: [(Field, &'static str); 8] = [
        (Field::Name, "name"),
        (Field::Protocol, "protocol"),
        (Field::Address, "address"),
        (Field::Port, "port"),
        (Field::User, "user"),
        (Field::Auth, "auth"),
        (Field::KeyFile, "key_file"),
        (Field::Secret, "secret"),
    ];

    pub fn from_word(word: &str) -> Option<Field> {
        Field::ALL.iter().find(|f| f.1 == word).map(|f| f.0)
    }

    pub fn word(self) -> &'static str {
        Field::ALL.iter().find(|f| f.0 == self).map_or("", |f| f.1)
    }
}

/// What the form holds, without the secret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// None: a new server.
    pub id: Option<String>,
    pub name: String,
    pub protocol: String,
    pub address: String,
    pub port: String,
    pub user: String,
    pub auth: String,
    pub key_file: String,
    /// The way of signing in that has a stored secret.
    stored_for: Option<String>,
    /// The owner asked to type a new one.
    pub replace: bool,
    pub forget: bool,
}

impl Draft {
    pub fn new() -> Draft {
        Draft {
            protocol: PROTOCOL_SSH.into(),
            auth: AUTH_PASSWORD.into(),
            ..Draft::default()
        }
    }

    pub fn of(server: &Server) -> Draft {
        Draft {
            id: Some(server.id.clone()),
            name: server.name.clone(),
            protocol: server.protocol.clone(),
            address: server.address.clone(),
            port: server.port.map(|p| p.to_string()).unwrap_or_default(),
            user: server.user.clone().unwrap_or_default(),
            auth: server.auth.clone(),
            key_file: server.key_file.clone().unwrap_or_default(),
            stored_for: server.has_secret.then(|| server.auth.clone()),
            replace: false,
            forget: false,
        }
    }

    pub fn set_protocol(&mut self, protocol: &str) {
        self.protocol = protocol.to_string();
        if !auths(protocol).iter().any(|(word, _)| *word == self.auth) {
            self.auth = AUTH_PASSWORD.into();
        }
    }

    /// A secret is stored for what is chosen now: "Saved", with "Replace" and "Forget". Core
    /// deletes it by itself when the way of signing in changes.
    pub fn has_saved(&self) -> bool {
        self.stored_for.as_deref() == Some(self.auth.as_str())
    }

    pub fn shows_secret_field(&self) -> bool {
        takes_secret(&self.auth) && (!self.has_saved() || self.replace)
    }

    fn input(&self) -> Result<ServerInput, (Field, String)> {
        let port = match self.port.trim() {
            "" => None,
            typed => match typed.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => return Err((Field::Port, "The port is 1 to 65535.".into())),
            },
        };
        let given = |text: &str| Some(text.trim().to_string()).filter(|t| !t.is_empty());
        Ok(ServerInput {
            id: self.id.clone(),
            name: self.name.trim().to_string(),
            protocol: self.protocol.clone(),
            address: self.address.trim().to_string(),
            port,
            user: given(&self.user),
            auth: self.auth.clone(),
            key_file: given(&self.key_file).filter(|_| self.auth == AUTH_KEY_FILE),
            database: None,
            tls: None,
            ca_name: None,
            through: None,
            aws: None,
            limits: None,
            hide: Vec::new(),
        })
    }

    /// The parameters of `servers.save`. The secret is sent only when one was typed into a field
    /// that is on screen.
    pub fn save_params(
        &self,
        session: &str,
        secret: Option<&Secret>,
    ) -> Result<Value, (Field, String)> {
        let server = self.input()?;
        let mut params = json!({"session_id": session, "server": server});
        match secret.filter(|s| !s.is_empty() && self.shows_secret_field()) {
            Some(secret) => params["secret"] = secret.expose().into(),
            None if self.forget && self.has_saved() => params["forget_secret"] = true.into(),
            None => {}
        }
        Ok(params)
    }
}

// ----- databases -----

pub const ADD_DATABASE: &str = "Add database";
pub const EDIT_DATABASE: &str = "Edit database";
pub const HOWTO: &str = "How to make a login that can only read";
pub const HIDE_HELP: &str =
    "Separated by commas. A query can rename a column, so this is no barrier.";
pub const REPLICA_HELP: &str = "Use a replica if you have one.";
pub const CA_NONE: &str = "There is no certificate in this file.";
pub const REACHES_DATABASES: &str =
    "This agent reaches them by name: yard connect NAME, or yard query NAME for a database";
pub const CA_TOO_BIG: &str = "This file is too big for a CA file.";

/// The kinds of database the form offers: what this Core, its list and this app know. `capable`:
/// Core says the capability `databases`. Empty: no database is offered.
pub fn database_protocols(list: &Servers, capable: bool) -> Vec<String> {
    let known = list
        .database_protocols
        .iter()
        .filter(|p| capable && is_database(p));
    known.cloned().collect()
}

pub fn database_word(protocol: &str) -> String {
    match protocol {
        PROTOCOL_POSTGRES => "Postgres".into(),
        PROTOCOL_MONGODB => "MongoDB".into(),
        other => crate::copies::visible(other),
    }
}

/// `user@address / database`, and the port when one is set.
pub fn database_target(server: &Server) -> String {
    match &server.database {
        Some(database) => format!("{} / {}", target(server), crate::copies::visible(database)),
        None => target(server),
    }
}

/// The word at the top right of a database's row.
pub fn database_state_words(server: &Server, trying: bool, now: DateTime<Utc>) -> (String, Tone) {
    let reads = server.access.as_ref().filter(|a| a.reads_only);
    match reads {
        Some(access) if !trying && server.state == STATE_READY => (
            format!("Reads only \u{b7} {}", when(access.checked_at, now)),
            Tone::Good,
        ),
        _ => state_words(server, trying, now),
    }
}

/// "through db1 · 30 s, 500 rows"; a direct one has no first part.
pub fn route_words(server: &Server, list: &Servers) -> String {
    let limits = server.limits.unwrap_or_default();
    let limits = format!("{} s, {} rows", limits.seconds, limits.rows);
    let through = server.through.as_ref();
    match through.and_then(|id| list.servers.iter().find(|s| &s.id == id)) {
        Some(by) => format!(
            "through {} \u{b7} {limits}",
            crate::copies::visible(&by.name)
        ),
        None => limits,
    }
}

/// The tab's line: databases are asked, not connected to. `offered`: a database can be added.
pub fn intro_words(list: Option<&Servers>, offered: bool) -> &'static str {
    let listed = list.is_some_and(|l| l.servers.iter().any(|s| is_database(&s.protocol)));
    match offered || listed {
        true => REACHES_DATABASES,
        false => REACHES,
    }
}

/// The ways a certificate is checked, as the form offers them. "None" only behind a server,
/// and never with the AWS login, which is not sent without a verified certificate.
pub fn certificate_ways(through: bool, auth: &str) -> &'static [(&'static str, &'static str)] {
    const WAYS: &[(&str, &str)] = &[
        (TLS_PUBLIC, "Public authority"),
        (TLS_CA, "A CA file"),
        (TLS_PINNED, "This certificate only"),
        (TLS_NONE, "None (only through a server)"),
    ];
    match through && auth != AUTH_AWS_SSO {
        true => WAYS,
        false => &WAYS[..3],
    }
}

/// The ways of signing in to a database. The AWS login is Postgres' alone.
pub fn sign_in_ways(protocol: &str) -> &'static [(&'static str, &'static str)] {
    const WAYS: &[(&str, &str)] = &[
        (AUTH_PASSWORD, "Password"),
        (AUTH_AWS_SSO, "AWS login (SSO profile)"),
    ];
    match protocol {
        PROTOCOL_POSTGRES => WAYS,
        _ => &WAYS[..1],
    }
}

/// "global-bundle.pem · 108 certificates": what is shown of a stored CA file.
pub fn ca_words(ca: &CaPrint) -> String {
    let what = match ca.certificates {
        1 => "certificate",
        _ => "certificates",
    };
    format!(
        "{} \u{b7} {} {what}",
        crate::copies::visible(&ca.name),
        ca.certificates
    )
}

/// A CA file the owner chose. Its text goes to Core and nowhere else.
#[derive(Clone, PartialEq, Eq)]
pub struct CaFile {
    pub name: String,
    text: String,
}

impl std::fmt::Debug for CaFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaFile").field("name", &self.name).finish()
    }
}

impl CaFile {
    /// Reads at most 512 KB of a plain file. The error is the sentence to show.
    pub fn read(path: &std::path::Path) -> Result<CaFile, String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        // Asked first: opening a pipe would wait for a writer.
        if !std::fs::metadata(path)
            .map_err(|e| e.to_string())?
            .is_file()
        {
            return Err(CA_NONE.into());
        }
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_CA as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_CA {
            return Err(CA_TOO_BIG.into());
        }
        if bytes.is_empty() {
            return Err(CA_NONE.into());
        }
        Ok(CaFile {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            text: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}

/// A field of the database form, as `data.field` of a refusal names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseField {
    Name,
    Protocol,
    Address,
    Port,
    Database,
    User,
    Auth,
    Secret,
    Aws,
    Through,
    Tls,
    Limits,
    Hide,
}

impl DatabaseField {
    pub const ALL: [(DatabaseField, &'static str); 13] = [
        (DatabaseField::Name, "name"),
        (DatabaseField::Protocol, "protocol"),
        (DatabaseField::Address, "address"),
        (DatabaseField::Port, "port"),
        (DatabaseField::Database, "database"),
        (DatabaseField::User, "user"),
        (DatabaseField::Auth, "auth"),
        (DatabaseField::Secret, "secret"),
        (DatabaseField::Aws, "aws"),
        (DatabaseField::Through, "through"),
        (DatabaseField::Tls, "tls"),
        (DatabaseField::Limits, "limits"),
        (DatabaseField::Hide, "hide"),
    ];

    pub fn from_word(word: &str) -> Option<DatabaseField> {
        DatabaseField::ALL.iter().find(|f| f.1 == word).map(|f| f.0)
    }

    pub fn word(self) -> &'static str {
        DatabaseField::ALL
            .iter()
            .find(|f| f.0 == self)
            .map_or("", |f| f.1)
    }
}

/// What the database form holds, without the password.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DatabaseDraft {
    /// None: a new database.
    pub id: Option<String>,
    pub name: String,
    pub protocol: String,
    pub address: String,
    pub port: String,
    pub database: String,
    pub user: String,
    pub auth: String,
    pub profile: String,
    pub region: String,
    /// The id of the SSH server it is reached through.
    pub through: Option<String>,
    /// `tls.mode`.
    pub mode: String,
    /// A CA file chosen now.
    pub ca: Option<CaFile>,
    /// What Core says of the stored one.
    pub saved_ca: Option<CaPrint>,
    pub seconds: String,
    pub rows: String,
    /// Words separated by commas.
    pub hide: String,
    /// The kind and the way of signing in that have a stored password.
    stored_for: Option<(String, String)>,
    /// The owner asked to type a new password.
    pub replace: bool,
    pub forget: bool,
}

impl DatabaseDraft {
    pub fn new(protocol: &str) -> DatabaseDraft {
        let limits = Limits::default();
        DatabaseDraft {
            protocol: protocol.into(),
            auth: AUTH_PASSWORD.into(),
            mode: TLS_PUBLIC.into(),
            seconds: limits.seconds.to_string(),
            rows: limits.rows.to_string(),
            ..DatabaseDraft::default()
        }
    }

    pub fn of(server: &Server) -> DatabaseDraft {
        let limits = server.limits.unwrap_or_default();
        let aws = server.aws.clone();
        DatabaseDraft {
            id: Some(server.id.clone()),
            name: server.name.clone(),
            protocol: server.protocol.clone(),
            address: server.address.clone(),
            port: server.port.map(|p| p.to_string()).unwrap_or_default(),
            database: server.database.clone().unwrap_or_default(),
            user: server.user.clone().unwrap_or_default(),
            auth: server.auth.clone(),
            profile: aws.as_ref().map(|a| a.profile.clone()).unwrap_or_default(),
            region: aws.map(|a| a.region).unwrap_or_default(),
            through: server.through.clone(),
            mode: server
                .tls
                .as_ref()
                .map_or_else(|| TLS_PUBLIC.into(), |t| t.mode.clone()),
            ca: None,
            saved_ca: server.tls.as_ref().and_then(|t| t.ca.clone()),
            seconds: limits.seconds.to_string(),
            rows: limits.rows.to_string(),
            hide: server.hide.join(", "),
            stored_for: server
                .has_secret
                .then(|| (server.protocol.clone(), server.auth.clone())),
            replace: false,
            forget: false,
        }
    }

    pub fn set_protocol(&mut self, protocol: &str) {
        self.protocol = protocol.to_string();
        if !sign_in_ways(protocol).iter().any(|w| w.0 == self.auth) {
            self.auth = AUTH_PASSWORD.into();
        }
    }

    pub fn set_auth(&mut self, auth: &str) {
        self.auth = auth.to_string();
        if auth == AUTH_AWS_SSO && self.mode == TLS_NONE {
            self.mode = TLS_PUBLIC.into();
        }
    }

    pub fn set_through(&mut self, through: Option<String>) {
        self.through = through;
        if self.through.is_none() && self.mode == TLS_NONE {
            self.mode = TLS_PUBLIC.into();
        }
    }

    /// A password is stored for what is chosen. Core deletes it when the kind or the way of
    /// signing in changes.
    pub fn has_saved(&self) -> bool {
        self.auth == AUTH_PASSWORD
            && self
                .stored_for
                .as_ref()
                .is_some_and(|(kind, auth)| *kind == self.protocol && *auth == self.auth)
    }

    pub fn shows_secret_field(&self) -> bool {
        self.auth == AUTH_PASSWORD && (!self.has_saved() || self.replace)
    }

    fn input(&self) -> Result<ServerInput, (DatabaseField, String)> {
        let port = match self.port.trim() {
            "" => None,
            typed => match typed.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => return Err((DatabaseField::Port, "The port is 1 to 65535.".into())),
            },
        };
        // The range is Core's to say; what is no number cannot be sent to it.
        let (Ok(seconds), Ok(rows)) = (self.seconds.trim().parse(), self.rows.trim().parse())
        else {
            let why =
                format!("The limits are 1 to {MAX_SECONDS} seconds and 1 to {MAX_ROWS} rows.");
            return Err((DatabaseField::Limits, why));
        };
        let given = |text: &str| Some(text.trim().to_string()).filter(|t| !t.is_empty());
        let ca = self.ca.as_ref().filter(|_| self.mode == TLS_CA);
        Ok(ServerInput {
            id: self.id.clone(),
            name: self.name.trim().to_string(),
            protocol: self.protocol.clone(),
            address: self.address.trim().to_string(),
            port,
            user: given(&self.user),
            auth: self.auth.clone(),
            key_file: None,
            database: given(&self.database),
            tls: Some(TlsInput {
                mode: self.mode.clone(),
                ca: ca.map(|ca| ca.text.clone()),
            }),
            ca_name: ca.map(|ca| ca.name.clone()),
            through: self.through.clone(),
            aws: (self.auth == AUTH_AWS_SSO).then(|| AwsLogin {
                profile: self.profile.trim().to_string(),
                region: self.region.trim().to_string(),
            }),
            limits: Some(Limits { seconds, rows }),
            hide: self.hide.split(',').filter_map(given).collect(),
        })
    }

    /// The parameters of `servers.save`, as `Draft::save_params` makes a server's.
    pub fn save_params(
        &self,
        session: &str,
        secret: Option<&Secret>,
    ) -> Result<Value, (DatabaseField, String)> {
        let server = self.input()?;
        let mut params = json!({"session_id": session, "server": server});
        match secret.filter(|s| !s.is_empty() && self.shows_secret_field()) {
            Some(secret) => params["secret"] = secret.expose().into(),
            None if self.forget && self.has_saved() => params["forget_secret"] = true.into(),
            None => {}
        }
        Ok(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Servers {
        serde_json::from_str(include_str!(
            "../../../../crates/proto/tests/fixtures/servers.json"
        ))
        .unwrap()
    }

    fn now() -> DateTime<Utc> {
        "2026-12-26T15:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_row_says_who_where_and_how_it_is() {
        let list = fixture();
        assert_eq!(target(&list.servers[0]), "deploy@db1.example");
        assert_eq!(target(&list.servers[1]), "192.0.2.17, port 2222");
        assert_eq!(protocol_word("ssh"), "SSH");
        assert_eq!(protocol_word("winrm"), "winrm");
        assert!(known_protocol("rdp") && !known_protocol("winrm"));
        let ready = state_words(&list.servers[0], false, now());
        assert!(ready.0.starts_with("Ready \u{b7} ") && ready.1 == Tone::Good);
        let new_key = state_words(&list.servers[1], false, now());
        assert_eq!(new_key, ("Needs you".into(), Tone::Attention));
        assert_eq!(
            problem_words(&list.servers[1]),
            Some(("Check the server's key.".into(), Tone::Plain))
        );
        let trying = state_words(&list.servers[1], true, now());
        assert_eq!(trying.0, "Trying\u{2026}");
        let untried = state_words(&list.servers[3], false, now());
        assert_eq!(untried.0, "Not tried yet");
        let mut odd = list.servers[0].clone();
        odd.state = "asleep".into();
        assert_eq!(state_words(&odd, false, now()).0, "asleep");
        odd.problem = Some(ServerProblem {
            kind: "moon".into(),
            text: "Wait for the moon.".into(),
        });
        assert_eq!(problem_words(&odd).unwrap().0, "Wait for the moon.");
        // It answers: said quietly, and the row does not claim the password works.
        odd.state = STATE_NEW.into();
        odd.problem = Some(ServerProblem {
            kind: "reached".into(),
            text: "It answers. The password was not tried.".into(),
        });
        odd.worked_at = None;
        let answers = state_words(&odd, false, now());
        assert_eq!(answers, ("Answers".into(), Tone::Quiet));
        odd.worked_at = Some(now());
        let answers = state_words(&odd, false, now());
        assert!(answers.0.starts_with("Answers \u{b7} ") && answers.1 == Tone::Quiet);
        assert_eq!(problem_words(&odd).unwrap().1, Tone::Quiet);
    }

    #[test]
    fn a_new_and_a_changed_key_show_what_is_offered() {
        let list = fixture();
        assert_eq!(key_to_accept(&list.servers[0]), None);
        let new = key_to_accept(&list.servers[1]).unwrap();
        assert_eq!(new.button, "Accept key");
        assert_eq!(
            new.fingerprint,
            "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"
        );
        assert_eq!(new.prints.len(), 1);
        assert_eq!(new.prints[0].key_type, "ED25519");
        let changed = key_to_accept(&list.servers[2]).unwrap();
        assert_eq!(changed.button, "Accept the new key");
        let shown: Vec<_> = changed
            .prints
            .iter()
            .map(|p| (p.label, p.key_type.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Accepted before", "ED25519"),
                ("The server shows now", "RSA")
            ]
        );
        assert_eq!(
            changed.fingerprint,
            "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"
        );
    }

    #[test]
    fn a_changed_key_is_said_in_words_and_asked_about() {
        let list = fixture();
        let changed = &list.servers[2];
        let said = state_words(changed, false, now());
        assert_eq!(said, ("Key changed".into(), Tone::Problem));
        assert_eq!(problem_words(changed).unwrap().1, Tone::Problem);
        let (heading, body, prints) = accept_question(changed, &key_to_accept(changed).unwrap());
        assert_eq!(heading, "Accept the new key?");
        assert!(
            body.starts_with("legacy no longer shows what you accepted."),
            "{body}"
        );
        assert_eq!(prints[0].0, "Accepted before \u{b7} ED25519");
        assert_eq!(prints[1].0, "Shown now \u{b7} RSA");
        assert!(prints[1].1.starts_with("SHA256:47DEQ"));
    }

    #[test]
    fn only_what_core_and_the_app_know_is_offered() {
        let mut list = fixture();
        list.protocols = vec!["ssh".into(), "winrm".into()];
        assert_eq!(offered_protocols(&list), ["ssh"]);
        assert!(usable_protocol(&list, "ssh"));
        assert!(!usable_protocol(&list, "rdp") && !usable_protocol(&list, "winrm"));
    }

    #[test]
    fn removing_names_what_is_deleted() {
        let list = fixture();
        assert_eq!(
            remove_question(&list.servers[0]),
            "Remove db1? Its password is deleted."
        );
        assert_eq!(remove_question(&list.servers[2]), "Remove legacy?");
    }

    fn typed() -> Draft {
        Draft {
            name: " db1 ".into(),
            address: "db1.internal".into(),
            ..Draft::new()
        }
    }

    #[test]
    fn the_form_sends_the_fields_of_a_server_and_leaves_out_the_empty_ones() {
        let mut draft = typed();
        let secret = Secret::new("hunter2");
        assert_eq!(
            draft.save_params("s", Some(&secret)).unwrap(),
            json!({"session_id": "s", "secret": "hunter2", "server": {"name": "db1",
                "protocol": "ssh", "address": "db1.internal", "auth": "password"}})
        );
        draft.port = "2222".into();
        draft.user = "deploy".into();
        draft.auth = AUTH_KEY_FILE.into();
        draft.key_file = "~/.ssh/id".into();
        assert_eq!(
            draft.save_params("s", Some(&Secret::new(""))).unwrap(),
            json!({"session_id": "s", "server": {"name": "db1", "protocol": "ssh",
                "address": "db1.internal", "port": 2222, "user": "deploy", "auth": "key_file",
                "key_file": "~/.ssh/id"}})
        );
        // Nothing typed into a hidden field is sent.
        draft.auth = AUTH_OWN.into();
        let params = draft.save_params("s", Some(&secret)).unwrap();
        assert!(params.get("secret").is_none() && params["server"].get("key_file").is_none());
        for wrong in ["0", "x", "70000"] {
            draft.port = wrong.into();
            assert_eq!(draft.save_params("s", None).unwrap_err().0, Field::Port);
        }
    }

    #[test]
    fn a_saved_password_is_replaced_or_forgotten_and_never_shown() {
        let mut draft = Draft::of(&fixture().servers[0]);
        assert!(draft.has_saved() && !draft.shows_secret_field());
        let secret = Secret::new("new");
        let params = draft.save_params("s", Some(&secret)).unwrap();
        assert!(params.get("secret").is_none(), "the field is not on screen");
        assert_eq!(params["server"]["id"], "s1");
        draft.replace = true;
        assert!(draft.shows_secret_field());
        let params = draft.save_params("s", Some(&secret)).unwrap();
        assert_eq!(params["secret"], "new");
        draft.replace = false;
        draft.forget = true;
        let params = draft.save_params("s", None).unwrap();
        assert_eq!(params["forget_secret"], true);
        // Another way of signing in has nothing saved.
        draft.auth = AUTH_KEY_FILE.into();
        assert!(!draft.has_saved() && draft.shows_secret_field());
        let params = draft.save_params("s", None).unwrap();
        assert!(params.get("forget_secret").is_none());
    }

    #[test]
    fn rdp_offers_a_password_or_its_own_program() {
        let words: Vec<_> = auths("rdp").iter().map(|a| a.1).collect();
        assert_eq!(words, ["Password", "The RDP program asks"]);
        assert_eq!(auths("ssh").len(), 3);
        assert_eq!(port_help("rdp"), "Empty: 3389");
        let mut draft = Draft::new();
        draft.auth = AUTH_KEY_FILE.into();
        draft.set_protocol("rdp");
        assert_eq!(draft.auth, AUTH_PASSWORD);
    }

    #[test]
    fn a_field_is_known_by_the_word_core_sends() {
        for (field, word) in Field::ALL {
            assert_eq!(Field::from_word(word), Some(field));
            assert_eq!(field.word(), word);
        }
        assert_eq!(Field::from_word("colour"), None);
    }

    #[test]
    fn an_older_answer_and_another_agents_do_not_replace_the_list() {
        let mut part = Part::default();
        assert!(part.show(Some("a".into())));
        assert!(!part.show(Some("a".into())));
        part.take(5, "a", Ok(fixture()));
        assert!(part.list("a").is_some() && part.list("b").is_none());
        let empty = Servers {
            servers: vec![],
            ..fixture()
        };
        part.take(4, "a", Ok(empty.clone()));
        part.take(9, "b", Ok(empty));
        assert_eq!(part.list("a").unwrap().servers.len(), 5);
        part.set_trying("a", "s1", true);
        assert!(part.is_trying("a", "s1") && !part.is_trying("b", "s1"));
        assert!(part.is_busy("a", "s1"));
        part.set_trying("a", "s1", false);
        assert!(!part.is_trying("a", "s1") && !part.is_busy("a", "s1"));
        part.set_held("a", "s1", true);
        assert!(part.is_busy("a", "s1") && !part.is_busy("a", "s2"));
    }
}
