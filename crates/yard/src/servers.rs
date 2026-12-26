//! `yard servers`: the list, and the helper `ssh` asks for the accepted host key.

use crate::client::{self, CallError};
use crate::commands::{Ctx, Failure};
use crate::{askpass, paths};
use serde_json::{json, Value};
use std::io::Write;
use std::time::Duration;
use switchyard_proto::databases::{PROTOCOL_MONGODB, PROTOCOL_POSTGRES};
use switchyard_proto::{error_code, method, Server, Servers, OUTCOME_OK, STATE_NEW, STATE_READY};

/// The server's revision, for the helpers that `ssh` starts.
pub(crate) const REVISION_VARIABLE: &str = "SWITCHYARD_SERVERS_REVISION";
pub const TOO_OLD: &str = "Update Switchyard on this computer to use servers.";
const TIMEOUT: Duration = Duration::from_secs(30);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 1 << 20;

/// `servers.list`, as answered and as read.
pub(crate) fn fetch(
    ctx: &Ctx,
    session: &str,
    limit: Duration,
) -> Result<(Value, Servers), Failure> {
    let answer = client::call(
        &ctx.socket,
        method::SERVERS_LIST,
        json!({"session_id": session}),
        limit,
        MAX_RESPONSE,
    )
    .map_err(|e| match e {
        CallError::Rpc(e) if e.code == error_code::METHOD_NOT_FOUND => Failure::new(TOO_OLD),
        CallError::Rpc(e) => Failure::new(e.message),
        e => e.into(),
    })?;
    let list = serde_json::from_value(answer.clone())
        .map_err(|_| Failure::new("Core answered a list of servers that cannot be read"))?;
    Ok((answer, list))
}

/// Text that came over the socket, fit for a terminal.
pub(crate) fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn destination(server: &Server) -> String {
    let user = match &server.user {
        Some(user) => format!("{user}@"),
        None => String::new(),
    };
    let port = match server.port {
        Some(port) => format!(", port {port}"),
        None => String::new(),
    };
    // Of a database only: Core refuses the field of another server.
    let database = match &server.database {
        Some(database) => format!(" / {database}"),
        None => String::new(),
    };
    format!("{user}{}{port}{database}", server.address)
}

fn protocol(server: &Server) -> &str {
    match server.protocol.as_str() {
        PROTOCOL_POSTGRES => "Postgres",
        PROTOCOL_MONGODB => "MongoDB",
        other => other,
    }
}

fn state(server: &Server) -> &str {
    match (&server.problem, server.state.as_str()) {
        (Some(problem), _) => &problem.text,
        (None, STATE_NEW) => "Not tried yet",
        (None, STATE_READY) if server.access.as_ref().is_some_and(|a| a.reads_only) => "Reads only",
        (None, STATE_READY) => "Ready",
        (None, other) => other,
    }
}

pub fn list(ctx: &Ctx, session: &str, json: bool, out: &mut dyn Write) -> Result<(), Failure> {
    let (answer, list) = fetch(ctx, session, TIMEOUT)?;
    let failed = |e: std::io::Error| Failure::new(format!("write failed: {e}"));
    if json {
        return writeln!(out, "{answer}").map_err(failed);
    }
    if list.servers.is_empty() {
        writeln!(out, "This agent has no servers. Only the user can add one.").map_err(failed)?;
    }
    let rows: Vec<[String; 4]> = list
        .servers
        .iter()
        .map(|s| {
            [
                plain(&s.name),
                plain(protocol(s)),
                plain(&destination(s)),
                plain(state(s)),
            ]
        })
        .collect();
    let width = |column: usize| rows.iter().map(|r| r[column].chars().count()).max();
    let (name, protocol, to) = (
        width(0).unwrap_or(0),
        width(1).unwrap_or(0),
        width(2).unwrap_or(0),
    );
    for row in &rows {
        writeln!(
            out,
            "{:name$}  {:protocol$}  {:to$}  {}",
            row[0], row[1], row[2], row[3]
        )
        .map_err(failed)?;
    }
    if let Some(note) = &list.note {
        writeln!(out, "{}", plain(note)).map_err(failed)?;
    }
    Ok(())
}

/// Reports the offered key and prints the known_hosts lines Core answers. `ssh` runs it: when
/// Core cannot be asked nothing is printed, and `ssh` then knows no key and stops.
pub fn host_key(
    ctx: &Ctx,
    id: &str,
    attempt: &str,
    asked: &str,
    key_type: &str,
    key: &str,
    out: &mut dyn Write,
) {
    let Some(session) = paths::session_id(ctx.session.clone()) else {
        return;
    };
    let Some(revision) = revision() else {
        return;
    };
    let mut params = json!({"session_id": session, "id": id, "revision": revision,
        "attempt": attempt, "asked": asked});
    // `ssh` says NONE when it only asks which keys are known.
    if key_type != "NONE" && key != "NONE" {
        params["key_type"] = json!(key_type);
        params["key"] = json!(key);
    }
    let offered = params.get("key").is_some();
    let Ok(answer) = client::call(
        &ctx.socket,
        method::SERVERS_HOST_KEY,
        params,
        TIMEOUT,
        MAX_RESPONSE,
    ) else {
        // `ssh` passes this to `yard connect`, which would otherwise take the server's key for a
        // wrong one. The call that only asks which keys are known decides nothing.
        if offered {
            let line = format!("{}{attempt}:{}\n", askpass::MARK, askpass::NO_KEY_ANSWER);
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        return;
    };
    for line in answer["lines"].as_array().into_iter().flatten() {
        if let Some(line) = line.as_str().filter(|l| !l.chars().any(char::is_control)) {
            let _ = writeln!(out, "{line}");
        }
    }
}

/// Of the server this `ssh` was started for; `yard connect` puts it into its environment.
pub(crate) fn revision() -> Option<u64> {
    std::env::var(REVISION_VARIABLE).ok()?.parse().ok()
}

/// The `LocalCommand` of `ssh`: the login worked. `ssh` waits for it, and its output is the
/// remote command's, so it prints nothing and fails at nothing.
pub fn logged_in(ctx: &Ctx, id: &str, attempt: &str) {
    let Some(session) = paths::session_id(ctx.session.clone()) else {
        return;
    };
    let Some(revision) = revision() else {
        return;
    };
    let _ = client::call(
        &ctx.socket,
        method::SERVERS_RESULT,
        json!({"session_id": session, "id": id, "attempt": attempt, "revision": revision,
            "outcome": OUTCOME_OK}),
        LOGIN_TIMEOUT,
        MAX_RESPONSE,
    );
}
