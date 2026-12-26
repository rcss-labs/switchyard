//! The AWS login of RDS: a token of an SSO profile as the password.
//!
//! `yard` judges the profile by the configuration file, with the rules of the AWS Inbox
//! ([`switchyard_secrets::sso_profiles`]): plain SSO or nothing. It runs `aws` with an environment
//! that cannot name another login or server, and takes the token from its standard output. It
//! never runs `aws sso login`.

use super::Secret;
use crate::tools;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use switchyard_proto::AwsLogin;
use switchyard_secrets::sso_profiles;
use zeroize::Zeroizing;

/// The time of all the calls of `aws` for one token.
const LIMIT: Duration = Duration::from_secs(20);
/// The longest token, and the most that is kept of anything `aws` prints.
const MOST: usize = 8 * 1024;
/// The largest configuration file.
const MOST_CONFIG: u64 = 1024 * 1024;

/// As `REMOVED_VARIABLES` of `crates/secrets/src/aws_profiles.rs`, which is private: variables
/// that would sign in as someone else than the profile, take a role, or send the SSO token to
/// another server.
const REMOVED_VARIABLES: [&str; 10] = [
    "AWS_ACCESS_KEY",
    "AWS_SECRET",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_PROFILE",
    "AWS_DEFAULT_PROFILE",
    "AWS_ROLE_",
    "AWS_WEB_IDENTITY",
    "AWS_CONTAINER_",
    "AWS_ENDPOINT_URL",
];
/// As `SET_VARIABLES` there.
const SET_VARIABLES: [(&str, &str); 6] = [
    ("BROWSER", "/usr/bin/false"),
    ("AWS_CLI_AUTO_PROMPT", "off"),
    ("AWS_CLI_ERROR_FORMAT", "legacy"),
    ("AWS_SHARED_CREDENTIALS_FILE", "/dev/null"),
    ("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS", "true"),
    ("AWS_EC2_METADATA_DISABLED", "true"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwsFailed {
    NoProgram,
    /// The profile is no plain SSO profile.
    NotSso,
    /// The SSO login has expired or is missing.
    Expired,
    Failed,
}

/// The group of the `aws` that runs, or 0.
static RUNNING: AtomicI32 = AtomicI32::new(0);
/// The call is over: no `aws` is started or kept any more.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Ends an `aws` that runs, for a `yard` that ends before it has answered: it is in a group of its
/// own, which nothing else would end.
pub(crate) fn stop() {
    STOPPED.store(true, Ordering::SeqCst);
    let group = RUNNING.load(Ordering::SeqCst);
    if group > 0 {
        // SAFETY: a signal to the group of our own child.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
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

/// The file that `aws` reads. `AWS_CONFIG_FILE` is kept, because Core and the Runner read the
/// file it names and an owner may keep their profiles there. An agent can set it, as it can set
/// `HOME`; the file is judged by the same rules wherever it is.
fn config_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(named) = std::env::var_os("AWS_CONFIG_FILE").filter(|v| !v.is_empty()) else {
        return Some(home?.join(".aws/config"));
    };
    match Path::new(&named).strip_prefix("~") {
        Ok(rest) => Some(home?.join(rest)),
        Err(_) => Some(PathBuf::from(named)),
    }
}

/// A profile of SSO alone, with an account and a role: no other way to sign in beside it, which
/// `aws` would take first.
fn plain_sso(aws: &Path, profile: &str, deadline: Instant) -> Result<(), AwsFailed> {
    let file = match config_file().map(std::fs::File::open) {
        Some(Ok(file)) => file,
        Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(AwsFailed::NotSso),
        _ => return Err(AwsFailed::Failed),
    };
    // It may hold the keys of other profiles.
    let mut text = Zeroizing::new(String::new());
    file.take(MOST_CONFIG)
        .read_to_string(&mut text)
        .map_err(|_| AwsFailed::Failed)?;
    if !sso_profiles(&text).iter().any(|p| p.name == profile) {
        return Err(AwsFailed::NotSso);
    }
    // The list does not tell the role.
    let answer = run(
        aws,
        &["configure", "get", "sso_role_name", "--profile", profile],
        deadline,
    )?;
    match answer.status.code() {
        Some(0) if !answer.stdout.trim_ascii().is_empty() => Ok(()),
        // `configure get` ends with 1 for a value that is not there.
        Some(0 | 1) => Err(AwsFailed::NotSso),
        _ => Err(AwsFailed::Failed),
    }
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
    RUNNING.store(0, Ordering::SeqCst);
    if let Ok(group) = i32::try_from(child.id()) {
        // SAFETY: a signal to the group of our own child, which is not yet waited for.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    let _ = child.wait();
}

/// One call of `aws`: each argument as it is, nothing to read, ended at `deadline`.
fn run(aws: &Path, arguments: &[&str], deadline: Instant) -> Result<Answer, AwsFailed> {
    let mut command = Command::new(aws);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if REMOVED_VARIABLES.iter().any(|p| text.starts_with(p)) {
            command.env_remove(&name);
        }
    }
    if STOPPED.load(Ordering::SeqCst) {
        return Err(AwsFailed::Failed);
    }
    let mut child = command
        .envs(SET_VARIABLES)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| AwsFailed::NoProgram)?;
    RUNNING.store(i32::try_from(child.id()).unwrap_or(0), Ordering::SeqCst);
    // Looked at after the number is written: `stop` sees the number, or this sees `stop`.
    if STOPPED.load(Ordering::SeqCst) {
        end(&mut child);
        return Err(AwsFailed::Failed);
    }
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
                RUNNING.store(0, Ordering::SeqCst);
                return Ok(Answer {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) if !left().is_zero() => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                end(&mut child);
                return Err(AwsFailed::Failed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn after_the_stop_no_aws_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("started");
        super::stop();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let made = super::run(
            std::path::Path::new("/usr/bin/touch"),
            &[file.to_str().unwrap()],
            deadline,
        );
        assert!(made.is_err() && !file.exists());
    }
}
