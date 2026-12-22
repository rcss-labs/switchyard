use crate::secret::Secret;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A subprocess invocation. `args` are plain argv and must never hold secrets;
/// secret input goes through `stdin`.
#[derive(Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Option<Secret>,
    /// Environment variables set on the child (values may be secrets).
    pub env_set: Vec<(String, Secret)>,
    /// Inherited variables whose names start with any of these are removed from the child.
    pub env_remove_prefixes: Vec<String>,
    pub timeout: Duration,
}

impl CommandSpec {
    pub fn new(program: &str, args: Vec<String>) -> Self {
        CommandSpec {
            program: program.into(),
            args,
            stdin: None,
            env_set: Vec::new(),
            env_remove_prefixes: Vec::new(),
            timeout: Duration::from_secs(30),
        }
    }
    pub fn with_stdin(mut self, stdin: Secret) -> Self {
        self.stdin = Some(stdin);
        self
    }
    pub fn with_env(mut self, name: &str, value: Secret) -> Self {
        self.env_set.push((name.into(), value));
        self
    }
    pub fn without_env_prefix(mut self, prefix: &str) -> Self {
        self.env_remove_prefixes.push(prefix.into());
        self
    }
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("stdin", &self.stdin.as_ref().map(|_| "<redacted>"))
            .field(
                "env_set",
                &self.env_set.iter().map(|(k, _)| k).collect::<Vec<_>>(),
            )
            .field("env_remove_prefixes", &self.env_remove_prefixes)
            .finish()
    }
}

/// Result of a command. `stdout` may hold secrets, so it is a `Secret`.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    /// `None` when terminated by a signal.
    pub code: Option<i32>,
    pub stdout: Secret,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Injectable process execution so tests never touch real tools.
pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput>;
}

/// Runs real processes. Arguments are passed as argv, never through a shell.
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        for (name, _) in std::env::vars_os() {
            let name_str = name.to_string_lossy();
            if spec
                .env_remove_prefixes
                .iter()
                .any(|prefix| name_str.starts_with(prefix.as_str()))
            {
                command.env_remove(&name);
            }
        }
        for (name, value) in &spec.env_set {
            command.env(name, value.expose());
        }
        switchyard_proto::process::close_inherited_fds(&mut command);
        let mut child = command
            .stdin(if spec.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        if let Some(input) = &spec.stdin {
            let mut pipe = child.stdin.take().expect("stdin was piped");
            let bytes = input.expose().as_bytes().to_vec();
            // Write on a thread so a child that never reads cannot block us past the timeout.
            std::thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            });
        }
        let mut out = child.stdout.take().expect("stdout was piped");
        let mut err = child.stderr.take().expect("stderr was piped");
        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.read_to_end(&mut buf);
            buf
        });

        let deadline = Instant::now() + spec.timeout;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "command timed out",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let stdout = out_thread.join().unwrap_or_default();
        let stderr = err_thread.join().unwrap_or_default();
        Ok(CommandOutput {
            code: status.code(),
            stdout: Secret::new(String::from_utf8_lossy(&stdout).into_owned()),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }
}
