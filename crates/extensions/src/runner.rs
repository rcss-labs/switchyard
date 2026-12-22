//! Running the agent CLIs: an injectable runner and the real one with a timeout.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Largest amount of stdout or stderr kept from one command.
const MAX_OUTPUT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    /// Added to the inherited environment.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("could not start {0}")]
    Spawn(String),
    #[error("command timed out")]
    Timeout,
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError>;
}

/// Runs real processes. Stdin is closed, so a CLI that wants to prompt fails instead of hanging.
pub struct SystemRunner;

fn drain<R: Read + Send + 'static>(mut pipe: R) -> std::sync::mpsc::Receiver<String> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut pipe).take(MAX_OUTPUT_BYTES).read_to_end(&mut bytes);
        let _ = send.send(String::from_utf8_lossy(&bytes).into_owned());
        // Keep draining so the child never blocks on a full pipe.
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
    });
    receive
}

impl CommandRunner for SystemRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        self.run_isolated(spec, None, false, None)
    }
}

impl SystemRunner {
    /// Like `run`, telling `on_start` the process group (its id is the child's) once started, with `input` on the program's stdin, and with `clear_env` the program gets
    /// only `spec.env` instead of Core's own environment added to.
    pub fn run_isolated(
        &self,
        spec: &CommandSpec,
        input: Option<&str>,
        clear_env: bool,
        on_start: Option<&dyn Fn(i32)>,
    ) -> Result<CommandOutput, RunError> {
        let mut command = Command::new(&spec.program);
        if clear_env {
            command.env_clear();
        }
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(k, v)| (k, v)))
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Own process group, so a timeout can stop the CLI's git or node children too.
            .process_group(0);
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        switchyard_proto::process::close_inherited_fds(&mut command);
        let mut child = command
            .spawn()
            .map_err(|_| RunError::Spawn(spec.program.clone()))?;
        let pid = child.id() as i32;
        if let Some(on_start) = on_start {
            on_start(pid);
        }
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            let input = input.as_bytes().to_vec();
            // Off the caller's thread: a program that never reads must not block the timeout.
            std::thread::spawn(move || {
                use std::io::Write;
                let _ = stdin.write_all(&input);
            });
        }
        let stdout = drain(child.stdout.take().expect("piped"));
        let stderr = drain(child.stderr.take().expect("piped"));
        let deadline = Instant::now() + spec.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    kill_group(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(RunError::Timeout);
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => return Err(RunError::Spawn(spec.program.clone())),
            }
        };
        // Anything the CLI left running would keep the pipes open.
        kill_group(pid);
        // A child that left the process group can still hold the pipes: wait for the output only
        // until the same deadline.
        let wait = |output: std::sync::mpsc::Receiver<String>| {
            output.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        };
        match (wait(stdout), wait(stderr)) {
            (Ok(stdout), Ok(stderr)) => Ok(CommandOutput {
                status: status.code().unwrap_or(-1),
                stdout,
                stderr,
            }),
            _ => Err(RunError::Timeout),
        }
    }
}

fn kill_group(pid: i32) {
    // SAFETY: plain signal to the process group created for this child; errors (already gone) are fine.
    unsafe {
        libc::killpg(pid, libc::SIGKILL);
    }
}
