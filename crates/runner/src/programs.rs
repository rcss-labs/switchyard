//! Where the owner's own programs are (`claude`, `codex`, and what they start in turn).
//!
//! A program started by launchd, systemd or ssh gets a short `PATH`. The one the owner knows is
//! put together by their shell's start-up files, so it is read from there.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const BEGIN: &str = "__switchyard_path_begin__";
const END: &str = "__switchyard_path_end__";
/// Start-up files print little; a shell that prints without end is not listened to for ever.
const MAX_OUTPUT_BYTES: u64 = 1024 * 1024;
/// A missing program makes the shell be asked again, but not for every call.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct ProgramFinder {
    home: PathBuf,
    /// The owner's shell; `None` uses only `base`.
    shell: Option<PathBuf>,
    /// The `PATH` of this process.
    base: OsString,
    timeout: Duration,
    known: Mutex<Option<(String, Instant)>>,
}

impl ProgramFinder {
    pub fn new(home: impl Into<PathBuf>, shell: Option<PathBuf>, base: OsString) -> Self {
        Self {
            home: home.into(),
            shell,
            base,
            timeout: Duration::from_secs(5),
            known: Mutex::new(None),
        }
    }

    /// `$SHELL` and `$PATH` of this process.
    pub fn from_env(home: impl Into<PathBuf>) -> Self {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|s| s.is_absolute())
            .or_else(|| {
                ["/bin/zsh", "/bin/bash"]
                    .iter()
                    .map(PathBuf::from)
                    .find(|s| s.exists())
            });
        Self::new(home, shell, std::env::var_os("PATH").unwrap_or_default())
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The owner's `PATH`, then what this process has besides. Blocks while the shell starts.
    pub fn path(&self) -> String {
        let mut known = self.known.lock().unwrap();
        if let Some((path, _)) = &*known {
            return path.clone();
        }
        let path = self.read();
        *known = Some((path.clone(), Instant::now()));
        path
    }

    /// Absolute path of `name`. Asks the shell again when it is missing, because the owner may
    /// just have installed it.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let search = |path: String| crate::tools::locate_in(name, None, Some(path.into()));
        if let Some(found) = search(self.path()) {
            return Some(found);
        }
        let mut known = self.known.lock().unwrap();
        match &*known {
            Some((path, at)) if at.elapsed() < ASK_AGAIN_AFTER => search(path.clone()),
            _ => {
                let path = self.read();
                *known = Some((path.clone(), Instant::now()));
                search(path)
            }
        }
    }

    /// `path()` for a program chosen by its full path: what lies beside it (such as `node`) is
    /// found as well.
    pub fn path_for(&self, program: &Path) -> String {
        let path = self.path();
        match program.parent().and_then(Path::to_str) {
            Some(dir) if dir.starts_with('/') && !path.split(':').any(|p| p == dir) => {
                format!("{path}:{dir}")
            }
            _ => path,
        }
    }

    fn read(&self) -> String {
        let shell = self.shell.as_deref().and_then(|shell| {
            // zsh and bash read the files that most installers change only when interactive.
            [&["-l", "-i", "-c"][..], &["-l", "-c"]]
                .iter()
                .find_map(|flags| ask_shell(shell, flags, &self.home, &self.base, self.timeout))
        });
        if shell.is_none() && self.shell.is_some() {
            tracing::warn!("the shell did not say its PATH; using the default folders");
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        let own = [".local/bin", "bin"].map(|d| self.home.join(d));
        let all = std::env::split_paths(shell.as_deref().unwrap_or_default())
            .chain(std::env::split_paths(&self.base))
            .chain(own);
        for dir in all.filter(|d| d.is_absolute()) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        std::env::join_paths(dirs)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn ask_shell(
    shell: &Path,
    flags: &[&str],
    home: &Path,
    base: &OsString,
    timeout: Duration,
) -> Option<String> {
    let mut command = Command::new(shell);
    command
        .args(flags)
        // printenv prints the exported value the same way in every shell.
        .arg(format!(
            "echo; echo {BEGIN}; /usr/bin/printenv PATH; echo {END}"
        ))
        .env("HOME", home)
        .env("PATH", base)
        .env("TERM", "dumb")
        .current_dir(if home.is_dir() { home } else { Path::new("/") })
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    switchyard_proto::process::close_inherited_fds(&mut command);
    // SAFETY: setsid(2) is async-signal-safe. Without a terminal of its own, an interactive shell
    // would try to take over the one Core was started from.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    // Not joined: something the start-up files left running could hold the pipe open.
    std::thread::spawn(move || {
        let lines = BufReader::new(stdout.take(MAX_OUTPUT_BYTES)).split(b'\n');
        let mut found: Option<String> = None;
        let mut inside = false;
        for line in lines.map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line).trim().to_string();
            if line == END {
                break;
            } else if line == BEGIN {
                inside = true;
            } else if inside && found.is_none() {
                found = Some(line);
            }
        }
        let _ = tx.send(found);
    });
    let path = rx.recv_timeout(timeout).ok().flatten();
    // SAFETY: the child leads a group of its own (setsid); an error only means it is gone.
    unsafe {
        libc::killpg(child.id() as i32, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    path.filter(|p| !p.is_empty())
}

/// The full path of a program the owner typed for this computer, or why it cannot be used.
pub fn check_typed(typed: &str, home: &Path) -> Result<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let typed = typed.trim();
    let path = match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(typed),
    };
    if !path.is_absolute() {
        return Err(format!("{typed} is not a full path (start with / or ~/)"));
    }
    match std::fs::metadata(&path) {
        Err(_) => Err(format!("{typed} does not exist")),
        Ok(m) if !m.is_file() => Err(format!("{typed} is not a program")),
        Ok(m) if m.permissions().mode() & 0o111 == 0 => {
            Err(format!("{typed} is not allowed to run as a program"))
        }
        Ok(_) => Ok(path.to_string_lossy().into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A shell whose start-up files run `startup` before the command it is given.
    fn finder(dir: &Path, startup: &str) -> ProgramFinder {
        let shell = dir.join("shell");
        script(
            &shell,
            &format!("{startup}\nfor last; do :; done\neval \"$last\""),
        );
        ProgramFinder::new(dir.join("home"), Some(shell), "/usr/bin:/bin".into())
            .with_timeout(Duration::from_secs(3))
    }

    #[test]
    fn a_program_that_only_the_shells_start_up_files_know_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("my tools");
        script(&tools.join("claude"), "");
        let f = finder(
            dir.path(),
            &format!(
                "echo Welcome; export PATH=\"{}:relative:$PATH\"",
                tools.display()
            ),
        );
        assert_eq!(f.find("claude"), Some(tools.join("claude")));
        let path = f.path();
        assert!(
            path.starts_with(&format!("{}:/usr/bin:/bin", tools.display())),
            "{path}"
        );
        assert!(!path.contains("relative"), "{path}");
    }

    #[test]
    fn a_shell_that_hangs_or_fails_leaves_the_usual_folders() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("home/.local/bin/claude");
        script(&claude, "");
        for startup in ["sleep 60", "exit 1"] {
            let f = finder(dir.path(), startup).with_timeout(Duration::from_millis(300));
            let started = Instant::now();
            assert_eq!(f.find("claude"), Some(claude.clone()), "{startup}");
            assert!(started.elapsed() < Duration::from_secs(5), "{startup}");
        }
    }

    #[test]
    fn something_left_running_by_the_start_up_files_does_not_hold_it_up() {
        let dir = tempfile::tempdir().unwrap();
        let f = finder(dir.path(), "sleep 20 & export PATH=/x:$PATH");
        let started = Instant::now();
        assert!(f.path().starts_with("/x:"));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn folders_beside_a_chosen_program_are_added_once() {
        let f = ProgramFinder::new("/h", None, "/usr/bin".into());
        assert_eq!(
            f.path_for(Path::new("/n/bin/claude")),
            "/usr/bin:/h/.local/bin:/h/bin:/n/bin"
        );
        assert_eq!(f.path_for(Path::new("/usr/bin/claude")), f.path());
    }
}
