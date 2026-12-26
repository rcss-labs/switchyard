//! The helper `ssh` asks for a password or passphrase. `ssh` reads what it writes to stdout.

use crate::{client, paths, proc};
use serde_json::json;
use std::io::Write;
use std::time::Duration;
use switchyard_proto::method;

/// Set for the `ssh` of `yard connect`, as `<server id>:<attempt>`.
pub const VARIABLE: &str = "SWITCHYARD_ASKPASS";
/// More than the 20 s Core gives its key store, which may wait for the owner to unlock it.
/// `ssh` sets no limit of its own on a helper: `ConnectTimeout` ends with the key exchange.
const TIMEOUT: Duration = Duration::from_secs(30);
/// The process of the `yard connect` above the `ssh` that asks.
pub const YARD_VARIABLE: &str = "SWITCHYARD_ASKPASS_YARD";
/// The start of the line with which the helper tells `yard` that it ended an `ssh`:
/// `<MARK><attempt>:<whose>`. Only the helper and `yard` know the attempt.
pub(crate) const MARK: &str = "switchyard-askpass:";
pub(crate) const OF_THE_SERVER: &str = "refused";
pub(crate) const OF_A_JUMP_HOST: &str = "jump";
/// From the host key helper: Core gave no answer, so `ssh` got no key.
pub(crate) const NO_KEY_ANSWER: &str = "core";
/// The longest question Core takes, in characters.
const MAX_PROMPT: usize = 300;

/// Writes the secret and a line end to stdout and answers 0; 1 and nothing on any failure.
/// A yes/no question is answered with `no`: `ssh` asks it about the unknown key of a jump host,
/// and nothing is accepted here.
///
/// Without a secret, the `ssh` that asks is ended: it would send an empty one, which the server
/// counts as a failed login. A jump host's `ssh` is never answered.
pub fn run(prompt: &str) -> i32 {
    if prompt.contains("(yes/no") {
        return answer("no");
    }
    // `ssh` also starts the helper to show a notice, which nothing hangs on.
    let asker = std::env::var_os("SSH_ASKPASS_PROMPT")
        .is_none()
        .then(asker)
        .flatten();
    let jump = asker.is_some_and(|asker| asker.jump);
    if !jump {
        if let Some(secret) = secret(prompt) {
            return answer(&secret);
        }
    }
    if let Some(asker) = asker {
        end(asker);
    }
    1
}

fn answer(text: &str) -> i32 {
    let mut out = std::io::stdout().lock();
    match writeln!(out, "{text}").and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// The `ssh` that asks, when it runs below our `yard connect`.
#[derive(Clone, Copy)]
struct Asker {
    pid: proc::Pid,
    /// Not the `ssh` that `yard` started, but one that that one runs.
    jump: bool,
}

fn asker() -> Option<Asker> {
    let yard: proc::Pid = std::env::var(YARD_VARIABLE).ok()?.parse().ok()?;
    // SAFETY: getppid has no preconditions.
    let pid = unsafe { libc::getppid() };
    if yard <= 1 || pid <= 1 || pid == yard {
        return None;
    }
    let mut above = proc::row(pid)?.ppid;
    let jump = above != yard;
    for _ in 0..16 {
        if above == yard {
            return Some(Asker { pid, jump });
        }
        if above <= 1 {
            break;
        }
        above = proc::row(above)?.ppid;
    }
    None
}

/// Tells `yard`, then ends the `ssh` that asks before it reads an answer.
fn end(asker: Asker) {
    let Some(attempt) = std::env::var(VARIABLE)
        .ok()
        .and_then(|v| Some(v.split_once(':')?.1.to_string()))
    else {
        return;
    };
    let whose = if asker.jump {
        OF_A_JUMP_HOST
    } else {
        OF_THE_SERVER
    };
    // One write, so that the line arrives whole.
    let line = format!("{MARK}{attempt}:{whose}\n");
    let _ = std::io::stderr().write_all(line.as_bytes());
    // SAFETY: our own parent, checked above to run below our `yard`. A parent that has ended
    // leaves us to another one, and then nothing is signalled.
    unsafe {
        if libc::getppid() == asker.pid {
            libc::kill(asker.pid, libc::SIGKILL);
        }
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
