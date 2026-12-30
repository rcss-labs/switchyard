//! The rules of a database that need the list or the engine (`docs/api.md`, "Databases").

use super::super::*;
use super::book::{Row, Stored};
use super::owner::Owner;
use base64::Engine as _;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use switchyard_proto::{
    is_database, pem_certificates, CaPrint, ServerInput, PROTOCOL_MONGODB, PROTOCOL_POSTGRES,
    PROTOCOL_SSH, TLS_CA,
};

/// The rules of `servers.save` that need the list: what a database goes through, what goes
/// through this server, and whether a CA file is there.
pub(super) fn save_problem(
    input: &ServerInput,
    rows: &[Row],
    old: Option<&Stored>,
    owner: &Owner,
) -> Option<RpcError> {
    let id = input.id.as_deref();
    if input.protocol != PROTOCOL_SSH {
        if let Some(problem) = id.and_then(|id| in_the_way(rows, id)) {
            return Some(problem);
        }
    }
    if !is_database(&input.protocol) {
        return None;
    }
    if let Some(through) = input.through.as_deref() {
        let fits = rows.iter().map(|row| &row.stored.server).any(|server| {
            server.id == through && server.protocol == PROTOCOL_SSH && id != Some(through)
        });
        if !fits {
            let sentence = match owner {
                Owner::Session(_) => "Choose an SSH server of this agent.",
                Owner::Saved => "Choose a saved SSH server.",
            };
            return Some(of_field("through", sentence));
        }
    }
    let tls = input.tls.as_ref()?;
    let stored = old.is_some_and(|old| !old.ca.is_empty());
    (tls.mode == TLS_CA && tls.ca.is_none() && !stored)
        .then(|| of_field("tls", "Choose the CA file."))
}

/// Why the server `id` stays an SSH server: a database goes through it.
pub(super) fn in_the_way(rows: &[Row], id: &str) -> Option<RpcError> {
    let servers = rows.iter().map(|row| &row.stored.server);
    let name = &servers
        .filter(|server| is_database(&server.protocol))
        .find(|server| server.through.as_deref() == Some(id))?
        .name;
    Some(conflict(format!(
        "{name} goes through this server. Change or remove {name} first."
    )))
}

fn of_field(field: &str, message: &str) -> RpcError {
    RpcError {
        data: Some(json!({ "field": field })),
        ..invalid(message)
    }
}

/// The certificates of a CA file in base64, and their print. Anything else in the file is
/// refused: nothing of it is kept.
pub(super) fn ca_of(text: &str, name: Option<&str>) -> Result<(Vec<String>, CaPrint), RpcError> {
    let certificates = pem_certificates(text).map_err(|why| of_field("tls", why))?;
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    for der in &certificates {
        digest.update(der);
    }
    let mut sha256 = String::new();
    for byte in digest.finish().as_ref() {
        let _ = write!(sha256, "{byte:02x}");
    }
    let print = CaPrint {
        name: name.unwrap_or("CA file").into(),
        certificates: certificates.len() as u32,
        sha256,
    };
    let base64 = &base64::engine::general_purpose::STANDARD;
    let kept = certificates.iter().map(|der| base64.encode(der)).collect();
    Ok((kept, print))
}

/// `LOGIN` and `DATABASE` are replaced by the owner: neither is used as a word of SQL.
const POSTGRES_HOWTO: &str = "\
-- Run as an administrator, connected to the database DATABASE.
-- Replace LOGIN, DATABASE and the password.
CREATE USER LOGIN PASSWORD 'a-long-password-of-its-own';

-- Either let it read every table (PostgreSQL 14 and newer):
GRANT pg_read_all_data TO LOGIN;
-- or, in place of that, only chosen tables:
--   GRANT USAGE ON SCHEMA public TO LOGIN;
--   GRANT SELECT ON public.orders TO LOGIN;

-- PostgreSQL 14 and older let everybody create in the schema public. Take that back:
REVOKE CREATE ON SCHEMA public FROM PUBLIC;

-- AWS login (RDS, Aurora): leave PASSWORD and what follows it out of CREATE USER, and:
--   GRANT rds_iam TO LOGIN;

-- Give it nothing else. Switchyard refuses a login that may change something: INSERT, UPDATE,
-- DELETE, TRUNCATE or MAINTAIN on a table or a column, UPDATE or USAGE on a sequence, CREATE,
-- an object of its own, or membership in a built-in role that is not a reading one.
";

const MONGODB_HOWTO: &str = "\
// Run in mongosh as an administrator. Replace LOGIN and DATABASE; it asks for the password.
// The user belongs in admin: Switchyard logs in there.
db.getSiblingDB(\"admin\").createUser({
  user: \"LOGIN\",
  pwd: passwordPrompt(),
  roles: [{ role: \"read\", db: \"DATABASE\" }]
})
";

/// For each database protocol, how to make a login that can only read.
pub(crate) fn howto() -> BTreeMap<String, String> {
    [
        (PROTOCOL_POSTGRES, POSTGRES_HOWTO),
        (PROTOCOL_MONGODB, MONGODB_HOWTO),
    ]
    .into_iter()
    .map(|(protocol, text)| (protocol.to_string(), text.to_string()))
    .collect()
}
