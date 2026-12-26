//! The way to a database through an SSH server of the agent: `ssh -W`.
//!
//! That is a connection to the server like any `yard connect`: the same options, key, password
//! and refusal rules, an attempt of its own, and its result reported.

use super::transport::{polled, Patience, Stream};
use crate::commands::{Ctx, Failure};
use crate::connect;
use crate::servers::plain;
use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{Server, Servers, OUTCOME_OK, STATE_NEEDS_YOU};

/// The first limit of a read: `ConnectTimeout` of `ssh`, and a key store that waits for the owner.
const LOGIN_PATIENCE: Duration = Duration::from_secs(45);
/// How long an `ssh` whose stream broke is given to end and say why.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// Of what `ssh` wrote to stderr, what is kept.
const TAIL: usize = 4096;
/// All that `ssh` says at `LogLevel=ERROR`, whatever kept the forward from working.
const NOT_FORWARDED: &str = "stdio forwarding failed";

/// The `ssh` that carries the stream. It ends when this is dropped.
///
/// It is also ended when the thread that opened it ends (Linux's parent death signal).
pub struct Tunnel {
    ctx: Ctx,
    session: String,
    jump: Server,
    database: String,
    target: String,
    attempt: String,
    program: std::path::PathBuf,
    args: Vec<String>,
    child: Child,
    supervisor: Option<Child>,
    said: Arc<Mutex<Vec<u8>>>,
    logged_in: Arc<AtomicBool>,
    all_read: mpsc::Receiver<()>,
    patience: Patience,
    reported: bool,
}

impl Tunnel {
    /// The timeouts of the stream.
    pub fn patience(&self) -> Patience {
        self.patience.clone()
    }

    /// After the stream broke or fell silent: what `ssh` says of it, if the failure is its
    /// server's, also when `ssh` still runs and has not logged in. `None`: the login had worked
    /// and the forward too, as far as is known, and the failure is the database's.
    pub fn failure(&mut self) -> Option<Failure> {
        let end = Instant::now() + LAST_WORDS;
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() >= end {
                if self.logged_in.load(Ordering::SeqCst) {
                    return None;
                }
                let server = plain(&self.jump.name);
                let why = format!("{server} has not logged in yet.");
                return Some(behind(&self.database, &server, &why));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.report(None)
    }

    /// Tells Core how `ssh` ended, once, and answers what there is to say of it.
    /// `stopped` is why `yard` ended it.
    fn report(&mut self, stopped: Option<&'static str>) -> Option<Failure> {
        if std::mem::replace(&mut self.reported, true) {
            return None;
        }
        let code = self.child.wait().ok().and_then(|status| status.code());
        let _ = self.all_read.recv_timeout(LAST_WORDS);
        let mark = connect::logged_in_mark(&self.attempt);
        // The mark is the `LocalCommand`'s word to `yard`, not one of `ssh`.
        let said: Vec<u8> = self
            .said
            .lock()
            .unwrap()
            .split_inclusive(|b| *b == b'\n')
            .filter(|line| line.trim_ascii() != mark.as_bytes())
            .flatten()
            .copied()
            .collect();
        let mut verdict = connect::verdict(
            code,
            &said,
            stopped,
            &self.attempt,
            &self.program,
            &self.args,
        );
        // The last line decides: a jump host of the owner's configuration says the same of its
        // own forward, and the line of the connection to the server follows it.
        let not_forwarded = verdict.tail.lines().last().map(str::trim) == Some(NOT_FORWARDED);
        if not_forwarded {
            // Only a connection that is logged in gets as far as the forward.
            (verdict.result, verdict.detail) = (OUTCOME_OK, None);
        }
        let logged_in = connect::report(
            &self.ctx,
            &self.session,
            &self.jump,
            &self.attempt,
            verdict.result,
            verdict.detail,
        );
        let server = plain(&self.jump.name);
        if not_forwarded {
            return Some(Failure::new(format!(
                "{server} did not forward to {}. It does not allow forwarding, or cannot reach it.",
                self.target
            )));
        }
        if logged_in || stopped.is_some() {
            return None;
        }
        connect::why(&self.ctx, &self.session, &self.jump, &verdict)
            .map(|why| behind(&self.database, &server, &why))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // An `ssh` that ended by itself has its own word; one that runs is ended.
        let running = matches!(self.child.try_wait(), Ok(None));
        if running {
            connect::end(&mut self.child);
        }
        connect::dismiss(self.supervisor.take());
        self.report(running.then_some(connect::DETAIL_DONE));
    }
}

fn behind(database: &str, server: &str, why: &str) -> Failure {
    Failure::new(format!(
        "{} goes through {server}: {}",
        plain(database),
        plain(why)
    ))
}

/// Starts the `ssh` of `jump` with `-W` to `target`. `list` is the one `jump` is from, and
/// `database` the name of what is reached.
pub fn open(
    ctx: &Ctx,
    session: &str,
    list: &Servers,
    database: &str,
    jump: &Server,
    target: (&str, u16),
) -> Result<(Box<dyn Stream>, Tunnel), Failure> {
    let failed = |why: &str| behind(database, &plain(&jump.name), why);
    if jump.state == STATE_NEEDS_YOU {
        return Err(failed(&connect::needs_the_user(jump)));
    }
    let attempt = connect::new_attempt().map_err(|e| failed(&format!("no random numbers: {e}")))?;
    let yard = connect::own_path().ok_or_else(|| failed("cannot find the path of `yard`"))?;
    let ssh =
        connect::forward_command(jump, &attempt, &yard, target).map_err(|e| failed(&e.message))?;
    let program = connect::ssh_program(ctx, session, jump, &attempt, &list.computer)
        .map_err(|e| failed(&e.message))?;
    let no_start = |e: std::io::Error| failed(&format!("`ssh` could not be started: {e}"));

    let mut child = connect::ssh_process(&program, &ssh, ctx, session, true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(no_start)?;
    let supervisor = connect::supervise(-(child.id() as libc::pid_t)).ok();
    let said = Arc::new(Mutex::new(Vec::new()));
    let (done, all_read) = mpsc::channel();
    let logged_in = Arc::new(AtomicBool::new(false));
    if let Some(mut pipe) = child.stderr.take() {
        let said = said.clone();
        let (logged_in, mark) = (logged_in.clone(), connect::logged_in_mark(&attempt));
        std::thread::spawn(move || {
            let mut buffer = [0u8; 1024];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut said: std::sync::MutexGuard<'_, Vec<u8>> = said.lock().unwrap();
                        said.extend_from_slice(&buffer[..n]);
                        // Looked for before the start is cut off.
                        if said.windows(mark.len()).any(|w| w == mark.as_bytes()) {
                            logged_in.store(true, Ordering::SeqCst);
                        }
                        let over = said.len().saturating_sub(TAIL);
                        said.drain(..over);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = done.send(());
        });
    }
    let patience = Patience::new(LOGIN_PATIENCE);
    let pipes = child.stdout.take().zip(child.stdin.take());
    // Built first: whatever fails from here on, dropping it ends `ssh`.
    let tunnel = Tunnel {
        ctx: Ctx {
            socket: ctx.socket.clone(),
            session: None,
        },
        session: session.to_string(),
        jump: jump.clone(),
        database: database.to_string(),
        target: connect::forward_target(target),
        attempt,
        program,
        args: ssh.args,
        child,
        supervisor,
        said,
        logged_in,
        all_read,
        patience: patience.clone(),
        reported: false,
    };
    let (out, into) = pipes.ok_or_else(|| failed("`ssh` could not be started"))?;
    let stream = polled(out, into, patience).map_err(no_start)?;
    Ok((stream, tunnel))
}
