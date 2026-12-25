//! How Core reaches a Runner: an `ssh` child process whose stdin/stdout carry the link.
//! The remote command is `switchyard-runner bridge`, which copies bytes to the Runner's
//! control socket. Host key checking is always on and cannot be configured away here.

use async_trait::async_trait;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::net::UnixStream;
use tokio::process::Command;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SshTargetError {
    #[error("ssh target is empty or longer than 255 bytes")]
    Length,
    #[error("ssh target must not start with '-'")]
    LeadingDash,
    #[error("ssh target contains a character that is not allowed: {0:?}")]
    BadChar(char),
}

/// Accepts `host`, `user@host`, `ssh://user@host:port` and ssh_config aliases; rejects anything
/// that could be read as an option or split into extra arguments.
pub fn validate_target(target: &str) -> Result<(), SshTargetError> {
    if target.is_empty() || target.len() > 255 {
        return Err(SshTargetError::Length);
    }
    if target.starts_with('-') {
        return Err(SshTargetError::LeadingDash);
    }
    for c in target.chars() {
        let ok = c.is_ascii_alphanumeric()
            || matches!(c, '.' | '_' | '-' | '@' | ':' | '/' | '[' | ']' | '%' | '+');
        if !ok {
            return Err(SshTargetError::BadChar(c));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SshOptions {
    /// The ssh binary. Tests point this at a fake; production uses `ssh`.
    pub program: String,
    /// Command run on the remote host. Fixed words only; never built from user input.
    pub remote_command: Vec<String>,
}

impl Default for SshOptions {
    fn default() -> Self {
        Self {
            program: "ssh".into(),
            // Where `yard host add` installs it, relative to the home folder ssh starts in.
            remote_command: vec![".local/bin/switchyard-runner".into(), "bridge".into()],
        }
    }
}

/// Full argv (program first) for the link to `target`.
pub fn ssh_argv(target: &str, options: &SshOptions) -> Result<Vec<String>, SshTargetError> {
    validate_target(target)?;
    let mut argv = vec![options.program.clone(), "-T".to_string()];
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ClearAllForwardings=yes",
        "ForwardAgent=no",
        "ForwardX11=no",
    ] {
        argv.push("-o".into());
        argv.push(option.into());
    }
    argv.push("--".into());
    argv.push(target.into());
    argv.extend(options.remote_command.iter().cloned());
    Ok(argv)
}

/// `127.0.0.1:LOCAL:HOST:PORT`, an address with colons in brackets.
fn forward_spec((local, host, port): (u16, &str, u16)) -> String {
    let host = match host.contains(':') {
        true => format!("[{host}]"),
        false => host.to_string(),
    };
    format!("127.0.0.1:{local}:{host}:{port}")
}

/// Full argv of the `ssh` of a tunnel: a master of its own on `socket` that forwards nothing.
/// What the owner's configuration forwards for the host (to their own terminal) is cleared;
/// the tunnel's one port is added afterwards with [`forward_argv`].
pub fn tunnel_argv(
    target: &str,
    options: &SshOptions,
    socket: &str,
) -> Result<Vec<String>, SshTargetError> {
    validate_target(target)?;
    let mut argv = vec![options.program.clone(), "-T".to_string()];
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "GatewayPorts=no",
        // Core reads why it failed and what a connection was refused with.
        "LogLevel=INFO",
        // One that went into the background would be another process than the one Core ends.
        "ControlPersist=no",
        "IgnoreUnknown=ForkAfterAuthentication",
        "ForkAfterAuthentication=no",
        // Theirs is for their own logins, not for every tunnel and every new try.
        "PermitLocalCommand=no",
    ] {
        argv.push("-o".into());
        argv.push(option.into());
    }
    argv.extend(["-N", "-M", "-S"].map(String::from));
    argv.push(socket.replace('%', "%%"));
    argv.push("--".into());
    argv.push(target.into());
    Ok(argv)
}

/// Full argv of the client that asks the master on `socket` for the tunnel's forward. It reads
/// no configuration, and the host name it must be given is not used.
pub fn forward_argv(options: &SshOptions, socket: &str, forward: (u16, &str, u16)) -> Vec<String> {
    let socket = socket.replace('%', "%%");
    let spec = forward_spec(forward);
    let program = options.program.as_str();
    [
        program, "-F", "none", "-S", &socket, "-O", "forward", "-L", &spec, "x",
    ]
    .map(String::from)
    .to_vec()
}

pub struct Transport {
    pub reader: Box<dyn AsyncRead + Send + Unpin>,
    pub writer: Box<dyn AsyncWrite + Send + Unpin>,
    /// Kept alive with the link, for example the ssh child (killed on drop).
    pub guard: Option<Box<dyn std::any::Any + Send + Sync>>,
}

#[async_trait]
pub trait Connector: Send + Sync + 'static {
    async fn connect(&self) -> io::Result<Transport>;
}

/// Supplies Core's link key for a host when a link is (re)connected.
pub type KeyProvider = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct SshConnector {
    argv: Vec<String>,
    key: Option<KeyProvider>,
}

impl SshConnector {
    pub fn new(target: &str, options: &SshOptions) -> Result<Self, SshTargetError> {
        Ok(Self {
            argv: ssh_argv(target, options)?,
            key: None,
        })
    }

    /// Sends the key as the first line on the ssh channel's stdin (an empty line without one).
    pub fn with_key(mut self, key: KeyProvider) -> Self {
        self.key = Some(key);
        self
    }
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
}

struct ChildGuard(#[allow(dead_code)] tokio::process::Child);

#[async_trait]
impl Connector for SshConnector {
    async fn connect(&self) -> io::Result<Transport> {
        let mut command = Command::new(&self.argv[0]);
        switchyard_proto::process::close_inherited_fds(command.as_std_mut());
        let mut child = command
            .args(&self.argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        {
            use tokio::io::AsyncWriteExt;
            let key = self.key.as_ref().and_then(|k| k()).unwrap_or_default();
            stdin.write_all(format!("{key}\n").as_bytes()).await?;
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        if let Some(stderr) = child.stderr.take() {
            // ssh explains host key and auth failures on stderr; surface them in the log.
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut budget = 50;
                while let Ok(Some(line)) = lines.next_line().await {
                    if budget == 0 {
                        break;
                    }
                    budget -= 1;
                    tracing::warn!(target: "ssh", "{}", line.chars().take(300).collect::<String>());
                }
            });
        }
        Ok(Transport {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            guard: Some(Box::new(std::sync::Mutex::new(ChildGuard(child)))),
        })
    }
}

/// Connects straight to a control socket; used on the local machine and in tests.
pub struct UnixConnector {
    pub path: PathBuf,
}

#[async_trait]
impl Connector for UnixConnector {
    async fn connect(&self) -> io::Result<Transport> {
        let stream = UnixStream::connect(&self.path).await?;
        let (r, w) = stream.into_split();
        Ok(Transport {
            reader: Box::new(r),
            writer: Box::new(w),
            guard: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_always_checks_host_keys_and_ends_options_before_the_target() {
        let argv = ssh_argv("sam@build-box", &SshOptions::default()).unwrap();
        assert!(argv.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(!argv.iter().any(|a| a.contains("StrictHostKeyChecking=no")));
        assert!(!argv.iter().any(|a| a.contains("UserKnownHostsFile")));
        let dashdash = argv.iter().position(|a| a == "--").unwrap();
        assert_eq!(argv[dashdash + 1], "sam@build-box");
        // Where `yard host add` put it: a non-login ssh has no ~/.local/bin in its PATH.
        assert_eq!(
            &argv[dashdash + 2..],
            [".local/bin/switchyard-runner", "bridge"]
        );
        assert!(argv.contains(&"BatchMode=yes".to_string()));
    }

    #[test]
    fn a_tunnel_is_a_master_without_forwards_and_one_forward_added_to_it() {
        let options = SshOptions::default();
        let argv = tunnel_argv("sam@build-box", &options, "/d/s").unwrap();
        let link = ssh_argv("sam@build-box", &options).unwrap();
        for option in link.iter().filter(|a| a.contains('=')) {
            assert!(argv.contains(option), "{option}");
        }
        assert!(argv.contains(&"ControlPersist=no".to_string()));
        // The owner's LocalCommand is for their own logins, not for each tunnel.
        assert!(argv.contains(&"PermitLocalCommand=no".to_string()));
        assert!(!link.contains(&"PermitLocalCommand=no".to_string()));
        assert!(!argv.contains(&"-L".to_string()));
        assert_eq!(
            argv[argv.len() - 6..],
            ["-N", "-M", "-S", "/d/s", "--", "sam@build-box"]
        );
        assert!(tunnel_argv("-oProxyCommand=evil", &options, "/d/s").is_err());
        let argv = forward_argv(&options, "/d/s", (15432, "fe80::1", 5432));
        assert_eq!(
            argv,
            [
                "ssh",
                "-F",
                "none",
                "-S",
                "/d/s",
                "-O",
                "forward",
                "-L",
                "127.0.0.1:15432:[fe80::1]:5432",
                "x"
            ]
        );
    }

    #[test]
    fn hostile_targets_are_rejected() {
        for bad in [
            "-oProxyCommand=evil",
            "host name",
            "host;rm",
            "host\n",
            "$(id)",
            "a`b`",
            "",
        ] {
            assert!(validate_target(bad).is_err(), "{bad:?} must be rejected");
        }
        for good in ["build-box", "u@h.example.com", "ssh://u@h:2222", "[::1]"] {
            assert!(validate_target(good).is_ok(), "{good:?}");
        }
    }
}
