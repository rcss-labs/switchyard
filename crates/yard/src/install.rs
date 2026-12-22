//! `yard host add`: copy the Runner to a remote Linux host and start it as a systemd user
//! service. Every ssh/scp call is argv-only, non-interactive and keeps host key checking on.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const UNIT: &str = "[Unit]
Description=Switchyard Runner (remote execution for Switchyard Core)
After=default.target

[Service]
Type=simple
ExecStart=%h/.local/bin/switchyard-runner serve
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
";

/// Where things come from; tests point these at fakes.
#[derive(Clone)]
pub struct InstallEnv {
    pub ssh: PathBuf,
    pub scp: PathBuf,
    pub runner_dirs: Vec<PathBuf>,
}

impl InstallEnv {
    pub fn from_env() -> Result<Self, String> {
        let program = |var: &str, name: &str| -> Result<PathBuf, String> {
            std::env::var_os(var)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| crate::tools::locate(name))
                .ok_or_else(|| format!("cannot find {name}; install OpenSSH or set {var}"))
        };
        let mut runner_dirs = Vec::new();
        if let Some(dir) = std::env::var_os("SWITCHYARD_RUNNER_DIR").filter(|v| !v.is_empty()) {
            runner_dirs.push(PathBuf::from(dir));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                runner_dirs.push(dir.join("../Resources/runner"));
            }
        }
        runner_dirs.push(PathBuf::from("/usr/lib/switchyard/runner"));
        Ok(Self {
            ssh: program("SWITCHYARD_SSH", "ssh")?,
            scp: program("SWITCHYARD_SCP", "scp")?,
            runner_dirs,
        })
    }
}

/// A target like `user@host` or `host`: no option-looking or whitespace/control characters.
pub fn valid_target(target: &str) -> bool {
    !target.is_empty()
        && !target.starts_with('-')
        && target.len() <= 255
        && target.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_' | ':' | '[' | ']' | '%')
        })
}

pub fn runner_file_name(machine: &str) -> Result<&'static str, String> {
    match machine {
        "x86_64" | "amd64" => Ok("switchyard-runner-linux-amd64"),
        "aarch64" | "arm64" => Ok("switchyard-runner-linux-arm64"),
        other => Err(format!(
            "unsupported remote architecture {other} (supported: x86_64, aarch64)"
        )),
    }
}

fn find_runner(dirs: &[PathBuf], file: &str) -> Result<PathBuf, String> {
    dirs.iter()
        .map(|d| d.join(file))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{file} not found in $SWITCHYARD_RUNNER_DIR, ../Resources/runner or /usr/lib/switchyard/runner"))
}

const SSH_OPTIONS: [&str; 4] = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes"];

fn run(mut command: Command, stdin: Option<&str>, what: &str) -> Result<String, String> {
    command.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("{what}: cannot start: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes())
            .map_err(|e| format!("{what}: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "{what} failed: {}",
            err.trim().lines().last().unwrap_or("no error output")
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ssh(
    env: &InstallEnv,
    target: &str,
    remote_command: &str,
    stdin: Option<&str>,
    what: &str,
) -> Result<String, String> {
    let mut c = Command::new(&env.ssh);
    c.args(SSH_OPTIONS)
        .arg("--")
        .arg(target)
        .arg(remote_command);
    run(c, stdin, what)
}

const RUNNER: &str = ".local/bin/switchyard-runner";
const HASH: &str = ".local/share/switchyard/runner-link.hash";

/// What an installation replaced on the host, so that a failure later on can put it back and the
/// old Runner and key keep working together.
pub struct Installed {
    env: InstallEnv,
    target: String,
    had_runner: bool,
    old_hash: Option<String>,
}

impl Installed {
    /// Puts the earlier Runner and link key back and starts it. Best effort: what cannot be
    /// undone is reported, not hidden.
    pub fn undo(&self, say: &mut dyn FnMut(&str)) {
        say("putting the earlier Runner and key back");
        let mut steps: Vec<(String, Option<&str>)> = Vec::new();
        if self.had_runner {
            steps.push((format!("mv -f {RUNNER}.prev {RUNNER}"), None));
        }
        match &self.old_hash {
            Some(hash) => steps.push((format!("umask 077 && cat > {HASH}"), Some(hash.as_str()))),
            None => steps.push((format!("rm -f {HASH}"), None)),
        }
        if self.had_runner {
            steps.push((
                "systemctl --user restart switchyard-runner.service".to_string(),
                None,
            ));
        }
        for (command, stdin) in steps {
            if let Err(e) = ssh(
                &self.env,
                &self.target,
                &command,
                stdin,
                "undoing the update",
            ) {
                say(&format!("could not undo a step: {e}"));
            }
        }
    }

    /// The new Runner is in use: the copy of the earlier one is no longer needed.
    pub fn finish(&self) {
        let _ = ssh(
            &self.env,
            &self.target,
            &format!("rm -f {RUNNER}.prev"),
            None,
            "cleaning up",
        );
    }
}

/// Installs and starts the Runner on `target`. `say` reports progress. If a step fails, the
/// host is put back as it was; on success the caller may still `undo` (Core refused the host).
pub fn install_runner(
    env: &InstallEnv,
    target: &str,
    link_key_hash: &str,
    say: &mut dyn FnMut(&str),
) -> Result<Installed, String> {
    if !valid_target(target) {
        return Err("the ssh target must look like user@host".into());
    }
    say("checking the host");
    let uname = ssh(env, target, "uname -sm", None, "ssh")?;
    let mut words = uname.split_whitespace();
    if words.next() != Some("Linux") {
        return Err(format!("remote hosts must run Linux (found: {uname})"));
    }
    let file = runner_file_name(words.next().unwrap_or(""))?;
    let local = find_runner(&env.runner_dirs, file)?;
    ssh(
        env,
        target,
        "command -v git >/dev/null",
        None,
        "checking for git",
    )
    .map_err(|_| "git must be installed on the remote host".to_string())?;

    say("copying the runner");
    ssh(
        env,
        target,
        "mkdir -p .local/bin .config/systemd/user",
        None,
        "ssh",
    )?;
    // What is there now, kept until the new one works.
    let old_hash = ssh(
        env,
        target,
        &format!("cat {HASH} 2>/dev/null || true"),
        None,
        "reading the earlier key",
    )?;
    let had_runner = ssh(
        env,
        target,
        &format!("if test -f {RUNNER}; then cp -p {RUNNER} {RUNNER}.prev && echo yes; fi"),
        None,
        "keeping the earlier runner",
    )? == "yes";
    let installed = Installed {
        env: env.clone(),
        target: target.to_string(),
        had_runner,
        old_hash: (!old_hash.is_empty()).then_some(old_hash),
    };
    let mut steps = || -> Result<(), String> {
        let mut scp = Command::new(&env.scp);
        let mut destination = OsString::from(target);
        destination.push(format!(":{RUNNER}.new"));
        scp.args(SSH_OPTIONS)
            .arg("--")
            .arg(Path::new(&local))
            .arg(destination);
        run(scp, None, "scp")?;
        ssh(
            env,
            target,
            &format!("chmod 755 {RUNNER}.new && mv -f {RUNNER}.new {RUNNER} && ln -sf switchyard-runner .local/bin/yard"),
            None,
            "installing the runner",
        )?;

        say("installing the link key");
        // Only the key's hash goes on the host: reading it there does not let anyone connect.
        ssh(
            env,
            target,
            &format!("umask 077 && mkdir -p .local/share/switchyard && chmod 700 .local/share/switchyard && cat > {HASH}"),
            Some(link_key_hash),
            "installing the link key",
        )?;
        say("starting the service");
        ssh(
            env,
            target,
            "cat > .config/systemd/user/switchyard-runner.service",
            Some(UNIT),
            "installing the service",
        )?;
        ssh(
            env,
            target,
            "systemctl --user daemon-reload && systemctl --user enable switchyard-runner.service && systemctl --user restart switchyard-runner.service",
            None,
            "starting the service",
        )?;
        Ok(())
    };
    match steps() {
        Ok(()) => Ok(installed),
        Err(e) => {
            installed.undo(say);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_that_could_be_options_or_shell_text_are_refused() {
        for bad in ["", "-oProxyCommand=x", "a b", "a;b", "$(x)", "host\n"] {
            assert!(!valid_target(bad), "{bad:?}");
        }
        for good in ["me@host.example", "host", "10.0.0.5", "me@[::1]"] {
            assert!(valid_target(good), "{good}");
        }
    }

    #[test]
    fn architectures_map_to_runner_files() {
        assert_eq!(
            runner_file_name("x86_64").unwrap(),
            "switchyard-runner-linux-amd64"
        );
        assert_eq!(
            runner_file_name("aarch64").unwrap(),
            "switchyard-runner-linux-arm64"
        );
        assert!(runner_file_name("riscv64").is_err());
    }
}
