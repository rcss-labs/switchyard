//! The helper `ssh` asks for a password or passphrase. `ssh` reads what it writes to stdout.

use crate::{client, paths};
use serde_json::json;
use std::io::Write;
use std::time::Duration;
use switchyard_proto::method;

/// Set for the `ssh` of `yard connect`, as `<server id>:<attempt>`.
pub const VARIABLE: &str = "SWITCHYARD_ASKPASS";
const TIMEOUT: Duration = Duration::from_secs(20);
/// The longest question Core takes, in characters.
const MAX_PROMPT: usize = 300;

/// Writes the secret and a line end to stdout and answers 0; 1 and nothing on any failure.
/// A yes/no question is answered with `no`: `ssh` asks it about the unknown key of a jump host,
/// and nothing is accepted here.
pub fn run(prompt: &str) -> i32 {
    let answer = if prompt.contains("(yes/no") {
        Some("no".to_string())
    } else {
        secret(prompt)
    };
    let Some(answer) = answer else { return 1 };
    let mut out = std::io::stdout().lock();
    match writeln!(out, "{answer}").and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn secret(prompt: &str) -> Option<String> {
    let value = std::env::var(VARIABLE).ok()?;
    let (id, attempt) = value.split_once(':')?;
    let answer = client::call(
        &paths::socket_path(None)?,
        method::SERVERS_SECRET,
        json!({"session_id": paths::session_id(None)?, "id": id,
            "revision": crate::servers::revision()?, "attempt": attempt,
            "prompt": shortened(prompt)}),
        TIMEOUT,
        64 << 10,
    )
    .ok()?;
    Some(answer["secret"].as_str()?.to_string())
}

/// A long path makes a long question. What tells the questions apart is kept: the start of the
/// one for a passphrase, the end of any other.
fn shortened(prompt: &str) -> String {
    let count = prompt.chars().count();
    let skip = if prompt.starts_with("Enter passphrase for key") {
        0
    } else {
        count.saturating_sub(MAX_PROMPT)
    };
    prompt.chars().skip(skip).take(MAX_PROMPT).collect()
}
