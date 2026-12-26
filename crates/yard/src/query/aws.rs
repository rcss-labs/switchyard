//! The AWS login of RDS: a token of an SSO profile as the password.
//!
//! Only `aws` reads the owner's AWS files. `yard` asks it what the profile is, refuses one that is
//! not plain SSO, and takes the token from its standard output. It never runs `aws sso login`.

use super::Secret;
use crate::tools;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use switchyard_proto::AwsLogin;
use zeroize::Zeroizing;

/// The time of all the calls of `aws` for one token.
const LIMIT: Duration = Duration::from_secs(20);
/// The longest token, and the most that is kept of anything `aws` prints.
const MOST: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwsFailed {
    NoProgram,
    /// The profile is no plain SSO profile.
    NotSso,
    /// The SSO login has expired or is missing.
    Expired,
    Failed,
}

/// The token of `aws rds generate-db-auth-token`.
pub fn token(login: &AwsLogin, address: &str, port: u16, user: &str) -> Result<Secret, AwsFailed> {
    token_within(login, address, port, user, LIMIT)
}

/// [`token`] with a limit of the caller's, for the tests.
#[doc(hidden)]
pub fn token_within(
    login: &AwsLogin,
    address: &str,
    port: u16,
    user: &str,
    limit: Duration,
) -> Result<Secret, AwsFailed> {
    let aws = program().ok_or(AwsFailed::NoProgram)?;
    let deadline = Instant::now() + limit;
    plain_sso(&aws, &login.profile, deadline)?;
    let port = port.to_string();
    let answer = run(
        &aws,
        &[
            "rds",
            "generate-db-auth-token",
            "--hostname",
            address,
            "--port",
            &port,
            "--username",
            user,
            "--region",
            &login.region,
            "--profile",
            &login.profile,
        ],
        deadline,
    )?;
    if !answer.status.success() {
        let said = String::from_utf8_lossy(&answer.stderr);
        return Err(match is_sso_expired(&said) {
            true => AwsFailed::Expired,
            false => AwsFailed::Failed,
        });
    }
    let mut printed = answer.stdout;
    while printed.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
        printed.pop();
    }
    if printed.is_empty() || printed.len() > MOST || !printed.iter().all(u8::is_ascii_graphic) {
        return Err(AwsFailed::Failed);
    }
    // The bytes move into the `Secret`, which wipes them.
    String::from_utf8(std::mem::take(&mut *printed))
        .map(Secret::new)
        .map_err(|_| AwsFailed::Failed)
}

/// `$SWITCHYARD_AWS` (tests), else `aws` beside `yard` or on the PATH.
fn program() -> Option<PathBuf> {
    match std::env::var_os("SWITCHYARD_AWS").filter(|v| !v.is_empty()) {
        Some(path) => Some(PathBuf::from(path)).filter(|p| p.is_file()),
        None => tools::locate("aws"),
    }
}

/// A profile of SSO alone: no role to assume and no program that gives the keys.
fn plain_sso(aws: &Path, profile: &str, deadline: Instant) -> Result<(), AwsFailed> {
    let holds = |key: &str| -> Result<bool, AwsFailed> {
        let answer = run(
            aws,
            &["configure", "get", key, "--profile", profile],
            deadline,
        )?;
        // `configure get` ends with 1 for a value that is not there.
        match answer.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(AwsFailed::Failed),
        }
    };
    if holds("role_arn")? || holds("credential_process")? {
        return Err(AwsFailed::NotSso);
    }
    if holds("sso_session")? || holds("sso_start_url")? {
        return Ok(());
    }
    Err(AwsFailed::NotSso)
}

/// The words of the CLI for an SSO login that has expired or is missing, as the AWS Inbox tells
/// it apart: the same list as `is_sso_expired` of `crates/secrets/src/aws.rs`.
fn is_sso_expired(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("token has expired")
        || s.contains("sso session")
        || s.contains("aws sso login")
        || s.contains("error loading sso token")
        || s.contains("the sso session")
}

struct Answer {
    status: ExitStatus,
    stdout: Zeroizing<Vec<u8>>,
    stderr: Zeroizing<Vec<u8>>,
}

/// Reads a pipe to its end in a thread and keeps its first [`MOST`] bytes and one more, which
/// tells that there was more.
fn keep(mut pipe: impl Read + Send + 'static) -> Receiver<Zeroizing<Vec<u8>>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        // Never grows, so that no copy of a token is left behind.
        let mut kept = Zeroizing::new(Vec::with_capacity(MOST + 1));
        let mut chunk = Zeroizing::new([0u8; 1024]);
        while let Ok(read @ 1..) = pipe.read(&mut *chunk) {
            let room = (MOST + 1 - kept.len()).min(read);
            kept.extend_from_slice(&chunk[..room]);
        }
        let _ = send.send(kept);
    });
    receive
}

/// Ends the program with what it started: they are a group of their own.
fn end(child: &mut Child) {
    if let Ok(group) = i32::try_from(child.id()) {
        // SAFETY: a signal to the group of our own child, which is not yet waited for.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    let _ = child.wait();
}

/// One call of `aws`: each argument as it is, nothing to read, ended at `deadline`.
fn run(aws: &Path, arguments: &[&str], deadline: Instant) -> Result<Answer, AwsFailed> {
    let mut child = Command::new(aws)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| AwsFailed::NoProgram)?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        end(&mut child);
        return Err(AwsFailed::Failed);
    };
    let (stdout, stderr) = (keep(stdout), keep(stderr));
    let left = || deadline.saturating_duration_since(Instant::now());
    // The pipes close when the program ends; what it left running may hold them.
    let (Ok(stdout), Ok(stderr)) = (stdout.recv_timeout(left()), stderr.recv_timeout(left()))
    else {
        end(&mut child);
        return Err(AwsFailed::Failed);
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(Answer {
                    status,
                    stdout,
                    stderr,
                })
            }
            Ok(None) if !left().is_zero() => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                end(&mut child);
                return Err(AwsFailed::Failed);
            }
        }
    }
}
