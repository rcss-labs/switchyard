//! A private tmux server (`tmux -L <name>`) that hosts one session per agent.
//!
//! # How secrets stay out of process arguments
//!
//! `tmux new-session -e KEY=VALUE` puts the value in the tmux client's argv, which
//! any local user can read with `ps`. Instead, `new_session` starts the server and
//! feeds a tmux command script to `tmux source-file -` on **stdin**. The script
//! contains the environment, the working directory and the agent's argv (all
//! double-quoted with tmux's escaping rules), so none of it reaches a process
//! argument list. Only the session name and server name are in argv.
//!
//! Every tmux client is started with a scrubbed environment (an allowlist), because
//! the tmux server inherits the environment of the client that starts it and hands
//! it to every pane. Without this, the daemon's own variables (AWS profiles, tokens)
//! would leak into each agent.

use crate::state::{plan_answer, AnswerPlan};
use crate::{Result, WorkspaceError};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use switchyard_proto::ApprovalDecision;

/// Variables copied from the calling process into every tmux client (and so into
/// the server and its panes). Everything else is dropped.
const INHERITED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "TMUX_TMPDIR",
    "XDG_RUNTIME_DIR",
];

/// What an agent keeps of the environment tmux gives it, besides what Core sets for it.
const AGENT_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "COLORTERM",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "PWD",
    "SHLVL",
    "OLDPWD",
    "_",
];

#[derive(Debug, Clone)]
pub struct NewSession {
    /// `[A-Za-z0-9_-]+`.
    pub name: String,
    pub cwd: PathBuf,
    /// Added to the scrubbed base environment. May hold secrets.
    pub env: BTreeMap<String, String>,
    /// Program and arguments, executed directly (no shell).
    pub argv: Vec<String>,
    pub cols: u16,
    pub rows: u16,
}

impl NewSession {
    pub fn new(name: impl Into<String>, cwd: impl Into<PathBuf>, argv: Vec<String>) -> Self {
        Self {
            name: name.into(),
            cwd: cwd.into(),
            env: BTreeMap::new(),
            argv,
            cols: 200,
            rows: 50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneStatus {
    pub dead: bool,
    /// Exit code of the pane's process once dead.
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    CtrlC,
    Tab,
    Up,
    Down,
}

impl Key {
    fn tmux_name(self) -> &'static str {
        match self {
            Key::Enter => "Enter",
            Key::Escape => "Escape",
            Key::CtrlC => "C-c",
            Key::Tab => "Tab",
            Key::Up => "Up",
            Key::Down => "Down",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerOutcome {
    Sent {
        label: String,
    },
    /// No recognised prompt on screen; no keys were sent.
    NoPrompt,
    /// A different prompt than the approval's is on screen; no keys were sent.
    DetailMismatch,
}

#[derive(Debug, Clone)]
pub struct Tmux {
    server: String,
    binary: String,
    /// An explicit socket path (`-S`) instead of a name (`-L`): lets Core keep the socket in a
    /// private directory of its own that every agent sandbox hides.
    socket: Option<PathBuf>,
}

fn invalid(what: &'static str, reason: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Invalid {
        what,
        reason: reason.into(),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Quotes one word for tmux's command parser (double quotes, so `$`, `\` and `"`
/// are escaped; newlines become `\n`; nothing else is interpreted inside quotes).
fn quote(value: &str) -> Result<String> {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\0' => return Err(invalid("tmux argument", "contains a NUL byte")),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

impl Tmux {
    pub fn new(server_name: impl Into<String>) -> Self {
        Self {
            server: server_name.into(),
            binary: "tmux".into(),
            socket: None,
        }
    }

    pub fn with_socket(mut self, path: impl Into<PathBuf>) -> Self {
        self.socket = Some(path.into());
        self
    }

    /// `-S <path>` or `-L <name>`.
    fn server_args(&self) -> [String; 2] {
        match &self.socket {
            Some(path) => ["-S".into(), path.to_string_lossy().into_owned()],
            None => ["-L".into(), self.server.clone()],
        }
    }

    pub fn with_binary(mut self, binary: impl Into<String>) -> Self {
        self.binary = binary.into();
        self
    }

    pub fn server_name(&self) -> &str {
        &self.server
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear();
        for key in INHERITED_ENV {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.args(self.server_args()).stdin(Stdio::null());
        // The tmux server outlives Core: it must not keep any of Core's descriptors.
        switchyard_proto::process::close_inherited_fds(&mut cmd);
        cmd
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(self.command().args(args).output()?)
    }

    fn run_ok(&self, args: &[&str]) -> Result<String> {
        let out = self.run(args)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(WorkspaceError::Command {
                program: format!("tmux {}", args.first().copied().unwrap_or("")),
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            })
        }
    }

    /// Target for session-level commands: `=` means exact name match, the trailing
    /// `:` makes it also valid where a pane is expected.
    fn target(name: &str) -> Result<String> {
        if valid_name(name) {
            Ok(format!("={name}:"))
        } else {
            Err(invalid("session name", "must match [A-Za-z0-9_-]+"))
        }
    }

    /// argv for a terminal that attaches to the session. Contains no secrets.
    pub fn attach_argv(&self, name: &str) -> Result<Vec<String>> {
        Self::target(name)?;
        let [flag, value] = self.server_args();
        Ok(vec![
            self.binary.clone(),
            flag,
            value,
            "attach-session".into(),
            "-t".into(),
            format!("={name}"),
        ])
    }

    pub fn new_session(&self, spec: &NewSession) -> Result<()> {
        Self::target(&spec.name)?;
        if spec.argv.is_empty() {
            return Err(invalid("argv", "empty"));
        }
        // tmux silently falls back to $HOME for a cwd it cannot enter, which would
        // start an agent in the wrong place. A real, existing directory is required.
        if !std::fs::metadata(&spec.cwd).is_ok_and(|m| m.is_dir()) {
            return Err(invalid(
                "cwd",
                format!("{} is not an existing directory", spec.cwd.display()),
            ));
        }
        // The owner sees the program as in a terminal of their own, without a line of tmux.
        let mut script =
            String::from("set-option -g remain-on-exit on\nset-option -g status off\n");
        script.push_str(&format!(
            "new-session -d -s {} -x {} -y {} -c {}",
            quote(&spec.name)?,
            spec.cols,
            spec.rows,
            // `-c` is expanded as a tmux format; `##` is a literal `#`.
            quote(&spec.cwd.to_string_lossy().replace('#', "##"))?
        ));
        for (key, value) in &spec.env {
            let mut chars = key.chars();
            let valid_key = chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid_key {
                return Err(invalid("environment variable name", key.clone()));
            }
            script.push_str(&format!(" -e {}", quote(&format!("{key}={value}"))?));
        }
        script.push_str(" --");
        // The agent starts from a small environment of its own, whatever the tmux server holds
        // (terminal variables, a parent agent's CLAUDE_CODE_*, tmux's own TMUX*): everything
        // outside the allowlist and the names in `spec.env` is unset before the program runs.
        // Only names go into the command line, never values.
        let mut keep: Vec<&str> = AGENT_ENV.to_vec();
        keep.extend(spec.env.keys().map(String::as_str));
        let cleaner = format!(
            "for v in $(env | sed -n 's/^\\([A-Za-z_][A-Za-z0-9_]*\\)=.*/\\1/p'); do case \" {} \" in *\" $v \"*) ;; *) unset \"$v\" ;; esac; done; exec \"$@\"",
            keep.join(" ")
        );
        let argv: Vec<String> = ["/bin/sh", "-c", &cleaner, "sh"]
            .iter()
            .map(|s| s.to_string())
            .chain(spec.argv.iter().cloned())
            .collect();
        for arg in &argv {
            script.push(' ');
            script.push_str(&quote(arg)?);
        }
        script.push('\n');

        let mut client = self.command();
        // For PATH, tmux prefers the client's value to the one given with `-e`.
        if let Some(path) = spec.env.get("PATH") {
            client.env("PATH", path);
        }
        let mut child = client
            .args(["start-server", ";", "source-file", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(script.as_bytes())?;
        let out = child.wait_with_output()?;
        if out.status.success() && self.exists(&spec.name)? {
            Ok(())
        } else {
            // tmux echoes parse errors, which can quote script text; keep it short
            // and drop it entirely when a value could be in it.
            let message = if spec.env.is_empty() {
                String::from_utf8_lossy(&out.stderr).trim().to_string()
            } else {
                "tmux rejected the session (details withheld: environment is set)".to_string()
            };
            Err(WorkspaceError::Command {
                program: "tmux new-session".into(),
                message,
            })
        }
    }

    pub fn exists(&self, name: &str) -> Result<bool> {
        let target = format!("={name}");
        Self::target(name)?;
        Ok(self.run(&["has-session", "-t", &target])?.status.success())
    }

    pub fn list_sessions(&self) -> Result<Vec<String>> {
        let out = self.run(&["list-sessions", "-F", "#{session_name}"])?;
        if !out.status.success() {
            return Ok(Vec::new()); // no server running
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect())
    }

    /// `(session name, pid of the pane's first process)` for every pane on this server. Empty
    /// when no server is running.
    pub fn pane_pids(&self) -> Result<Vec<(String, u32)>> {
        let out = self.run(&["list-panes", "-a", "-F", "#{session_name} #{pane_pid}"])?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let (name, pid) = line.rsplit_once(' ')?;
                Some((name.to_string(), pid.trim().parse().ok()?))
            })
            .collect())
    }

    pub fn kill(&self, name: &str) -> Result<()> {
        let target = format!("={name}");
        Self::target(name)?;
        self.run_ok(&["kill-session", "-t", &target]).map(|_| ())
    }

    /// Stops the whole private server and removes its (otherwise stale) socket
    /// file. Used by tests and daemon shutdown.
    pub fn kill_server(&self) -> Result<()> {
        let socket = self
            .run(&["display-message", "-p", "#{socket_path}"])
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        let _ = self.run(&["kill-server"])?;
        if let Some(socket) = socket.filter(|s| !s.is_empty()) {
            let _ = std::fs::remove_file(socket);
        }
        Ok(())
    }

    /// Visible screen, wrapped lines joined, plus `history_lines` of scrollback.
    pub fn capture_pane(&self, name: &str, history_lines: u32) -> Result<String> {
        let target = Self::target(name)?;
        let start = format!("-{history_lines}");
        let mut args = vec!["capture-pane", "-p", "-J", "-t", &target];
        if history_lines > 0 {
            args.extend(["-S", &start]);
        }
        self.run_ok(&args)
    }

    /// The visible screen with its colours and styles (`-e`), to tell dim placeholders from text.
    pub fn capture_pane_styled(&self, name: &str) -> Result<String> {
        let target = Self::target(name)?;
        self.run_ok(&["capture-pane", "-p", "-J", "-e", "-t", &target])
    }

    pub fn pane_status(&self, name: &str) -> Result<PaneStatus> {
        let target = Self::target(name)?;
        let ask = || -> Result<(PaneStatus, bool)> {
            let out = self.run_ok(&[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{pane_dead}|#{pane_dead_status}|#{pane_dead_signal}",
            ])?;
            let parts: Vec<&str> = out.trim().split('|').collect();
            let field = |i: usize| parts.get(i).copied().unwrap_or("");
            let dead = field(0) == "1";
            let exit_code = if dead { field(1).parse().ok() } else { None };
            let unexplained = dead && exit_code.is_none() && field(2).is_empty();
            Ok((PaneStatus { dead, exit_code }, unexplained))
        };
        let (mut status, mut unexplained) = ask()?;
        // tmux 3.4 on Linux can miss the signal that a program ended: the pane is dead, but the
        // program stays a zombie and its exit code never arrives. tmux collects every ended
        // child when any child ends, so give it one.
        for _ in 0..5 {
            if !unexplained {
                break;
            }
            let _ = self.run(&["run-shell", "true"]);
            std::thread::sleep(std::time::Duration::from_millis(20));
            (status, unexplained) = ask()?;
        }
        Ok(status)
    }

    /// Types `text` literally (no key-name interpretation).
    pub fn send_text(&self, name: &str, text: &str) -> Result<()> {
        let target = Self::target(name)?;
        self.run_ok(&["send-keys", "-t", &target, "-l", "--", text])
            .map(|_| ())
    }

    pub fn send_key(&self, name: &str, key: Key) -> Result<()> {
        let target = Self::target(name)?;
        self.run_ok(&["send-keys", "-t", &target, key.tmux_name()])
            .map(|_| ())
    }

    /// Answers the permission dialog currently on screen, but only if it is
    /// recognised (and, when `expected_detail` is given, is the one asked about).
    /// Captures the visible screen and sends keys in the same call, so the check
    /// is as fresh as it can be; any doubt sends nothing.
    pub fn answer_prompt(
        &self,
        name: &str,
        decision: ApprovalDecision,
        expected_detail: Option<&str>,
    ) -> Result<AnswerOutcome> {
        let screen = self.capture_pane(name, 0)?;
        match plan_answer(&screen, decision, expected_detail) {
            AnswerPlan::Send { key, label } => {
                self.send_text(name, &key)?;
                Ok(AnswerOutcome::Sent { label })
            }
            AnswerPlan::NoPrompt => Ok(AnswerOutcome::NoPrompt),
            AnswerPlan::DetailMismatch => Ok(AnswerOutcome::DetailMismatch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};
    use tempfile::TempDir;

    /// Owns a uniquely named tmux server and kills only that server on drop.
    struct Fixture {
        tmux: Tmux,
        dir: TempDir,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let name = format!("swy-test-{}-{}-{}", tag, std::process::id(), rand_suffix());
            let mut tmux = Tmux::new(name);
            if std::path::Path::new("/opt/homebrew/bin/tmux").exists() {
                tmux = tmux.with_binary("/opt/homebrew/bin/tmux");
            }
            Self {
                tmux,
                dir: TempDir::new().unwrap(),
            }
        }

        fn sh(&self, name: &str, script: &str, env: &[(&str, &str)]) -> NewSession {
            let mut spec = NewSession::new(
                name,
                self.dir.path(),
                vec!["bash".into(), "-c".into(), script.into(), "bash".into()],
            );
            for (k, v) in env {
                spec.env.insert(k.to_string(), v.to_string());
            }
            spec
        }

        fn wait_for(&self, name: &str, needle: &str) -> String {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let screen = self.tmux.capture_pane(name, 0).unwrap();
                if screen.contains(needle) || Instant::now() > deadline {
                    return screen;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.tmux.kill_server();
        }
    }

    #[test]
    fn pane_pids_lists_the_first_process_of_each_session() {
        let fx = Fixture::new("panepid");
        assert!(fx.tmux.pane_pids().unwrap().is_empty(), "no server yet");
        fx.tmux
            .new_session(&fx.sh("sy-one", "echo $$ > pid.txt; sleep 30", &[]))
            .unwrap();
        let pids = fx.tmux.pane_pids().unwrap();
        assert_eq!(pids.len(), 1);
        assert_eq!(pids[0].0, "sy-one");
        let deadline = Instant::now() + Duration::from_secs(10);
        let shell_pid = loop {
            if let Ok(t) = fs::read_to_string(fx.dir.path().join("pid.txt")) {
                if let Ok(p) = t.trim().parse::<u32>() {
                    break p;
                }
            }
            assert!(Instant::now() < deadline, "script did not start");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(pids[0].1, shell_pid);
    }

    fn rand_suffix() -> u32 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    }

    #[test]
    fn the_agent_starts_from_a_small_environment_whatever_the_server_holds() {
        let f = Fixture::new("env");
        // A server started from a terminal full of terminal variables (as when a tmux server of
        // that terminal was already running).
        let mut start = Command::new(f.tmux.binary.clone());
        start
            .args(f.tmux.server_args())
            .arg("start-server")
            .env("ITERM_SESSION_ID", "w0t0p0")
            .env("TERM_PROGRAM", "iTerm.app")
            .env("TERM_SESSION_ID", "abc")
            .env("LC_TERMINAL", "iTerm2")
            .env("__CFBundleIdentifier", "com.googlecode.iterm2")
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli");
        assert!(start.status().unwrap().success());
        f.tmux
            .new_session(&f.sh(
                "agent-env",
                "env | sort > out.txt; echo done-env; sleep 30",
                &[("SWITCHYARD_SOCKET", "/tmp/s.sock")],
            ))
            .unwrap();
        f.wait_for("agent-env", "done-env");
        let seen = std::fs::read_to_string(f.dir.path().join("out.txt")).unwrap();
        for leaked in [
            "ITERM_",
            "TERM_PROGRAM",
            "TERM_SESSION_ID",
            "LC_TERMINAL",
            "__CFBundleIdentifier",
            "CLAUDECODE",
            "CLAUDE_CODE_",
            "TMUX",
        ] {
            assert!(
                !seen.lines().any(|l| l.starts_with(leaked)),
                "{leaked} reached the agent:\n{seen}"
            );
        }
        assert!(seen.contains("SWITCHYARD_SOCKET=/tmp/s.sock"), "{seen}");
        assert!(seen.lines().any(|l| l.starts_with("PATH=")), "{seen}");
        assert!(seen.lines().any(|l| l.starts_with("HOME=")), "{seen}");
    }

    #[test]
    fn session_lifecycle_exists_capture_kill() {
        let f = Fixture::new("life");
        assert!(!f.tmux.exists("agent-1").unwrap());
        f.tmux
            .new_session(&f.sh("agent-1", "echo hello-pane; sleep 30", &[]))
            .unwrap();
        assert!(f.tmux.exists("agent-1").unwrap());
        assert!(
            !f.tmux.exists("agent").unwrap(),
            "names match exactly, not by prefix"
        );
        assert!(f.wait_for("agent-1", "hello-pane").contains("hello-pane"));
        assert_eq!(f.tmux.list_sessions().unwrap(), ["agent-1"]);
        assert!(
            f.tmux.new_session(&f.sh("agent-1", "true", &[])).is_err(),
            "duplicate"
        );
        f.tmux.kill("agent-1").unwrap();
        assert!(!f.tmux.exists("agent-1").unwrap());
    }

    #[test]
    fn starts_in_the_given_directory_and_passes_argv_without_a_shell() {
        let f = Fixture::new("argv");
        let out = f.dir.path().join("out.txt");
        let tricky = "a b'c\"d$HOME`id`;#{pane_id}\\n\nsecond line";
        let mut spec = f.sh(
            "argv",
            r#"pwd > "$1"; printf %s "$2" >> "$1"; sleep 30"#,
            &[],
        );
        spec.argv.push(out.to_string_lossy().into_owned());
        spec.argv.push(tricky.into());
        f.tmux.new_session(&spec).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !out.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        let text = fs::read_to_string(&out).unwrap();
        let (pwd, rest) = text.split_once('\n').unwrap();
        assert_eq!(
            fs::canonicalize(pwd).unwrap(),
            fs::canonicalize(f.dir.path()).unwrap()
        );
        assert_eq!(rest, tricky);
    }

    #[test]
    fn environment_values_arrive_intact_and_never_appear_in_process_arguments() {
        let f = Fixture::new("env");
        let secret = "s3cr3t-VALUE-9f2c1e7a'\"$X #{pane_id}\nline2";
        let marker = "uniq-marker-token-7731";
        let out = f.dir.path().join("env.txt");
        let mut spec = f.sh(
            "env",
            r#"printf %s "$SWY_SECRET" > "$1"; sleep 30"#,
            &[("SWY_SECRET", secret)],
        );
        spec.argv.push(out.to_string_lossy().into_owned());
        spec.env.insert("SWY_MARKER".into(), marker.into());
        f.tmux.new_session(&spec).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !out.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(fs::read_to_string(&out).unwrap(), secret);

        let ps = Command::new("ps")
            .args(["-axww", "-o", "command="])
            .output()
            .unwrap();
        let ps = String::from_utf8_lossy(&ps.stdout);
        assert!(!ps.contains("s3cr3t-VALUE"), "secret visible in ps");
        assert!(!ps.contains(marker), "env value visible in ps");
    }

    #[test]
    fn the_callers_environment_is_not_inherited_by_panes() {
        let f = Fixture::new("scrub");
        std::env::set_var("SWY_LEAK_CANARY", "leaked");
        let out = f.dir.path().join("leak.txt");
        let mut spec = f.sh(
            "scrub",
            r#"printf %s "${SWY_LEAK_CANARY-unset}" > "$1"; sleep 30"#,
            &[],
        );
        spec.argv.push(out.to_string_lossy().into_owned());
        f.tmux.new_session(&spec).unwrap();
        std::env::remove_var("SWY_LEAK_CANARY");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !out.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(fs::read_to_string(&out).unwrap(), "unset");
    }

    #[test]
    fn rejects_bad_names_environment_keys_and_nul_bytes() {
        let f = Fixture::new("bad");
        for name in ["", "a:b", "a.b", "-x y", "=x"] {
            assert!(
                f.tmux.new_session(&f.sh(name, "true", &[])).is_err(),
                "{name}"
            );
            assert!(f.tmux.capture_pane(name, 0).is_err());
        }
        assert!(f
            .tmux
            .new_session(&f.sh("ok1", "true", &[("BAD KEY", "v")]))
            .is_err());
        assert!(f
            .tmux
            .new_session(&f.sh("ok2", "true", &[("K", "a\0b")]))
            .is_err());
        assert!(f
            .tmux
            .new_session(&NewSession::new("ok3", f.dir.path(), vec![]))
            .is_err());
    }

    /// The owner sees the agent's program and nothing of tmux.
    #[test]
    fn a_session_has_no_status_line() {
        let f = Fixture::new("bare");
        f.tmux.new_session(&f.sh("bare", "sleep 30", &[])).unwrap();
        let out = f.tmux.run(&["show-options", "-gv", "status"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "off");
    }

    #[test]
    fn failed_creation_does_not_echo_environment_values() {
        let f = Fixture::new("redact");
        f.tmux.new_session(&f.sh("dup", "sleep 30", &[])).unwrap();
        let err = f
            .tmux
            .new_session(&f.sh("dup", "sleep 30", &[("TOKEN", "hunter2-redact-me")]))
            .unwrap_err();
        assert!(!err.to_string().contains("hunter2"));
    }

    #[test]
    fn pane_status_reports_exit_code_after_the_process_ends() {
        let f = Fixture::new("dead");
        f.tmux.new_session(&f.sh("dead", "exit 3", &[])).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = f.tmux.pane_status("dead").unwrap();
            if status.dead {
                assert_eq!(status.exit_code, Some(3));
                break;
            }
            assert!(Instant::now() < deadline, "pane never died");
            std::thread::sleep(Duration::from_millis(50));
        }
        // The session survives so the screen can still be captured.
        assert!(f.tmux.exists("dead").unwrap());
        f.tmux.new_session(&f.sh("alive", "sleep 30", &[])).unwrap();
        assert_eq!(
            f.tmux.pane_status("alive").unwrap(),
            PaneStatus {
                dead: false,
                exit_code: None
            }
        );
    }

    #[test]
    fn send_text_is_literal_and_send_key_presses_keys() {
        let f = Fixture::new("keys");
        f.tmux
            .new_session(&f.sh("keys", "read line; echo GOT:$line; sleep 30", &[]))
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        f.tmux.send_text("keys", "Enter C-c $HOME").unwrap();
        f.tmux.send_key("keys", Key::Enter).unwrap();
        let screen = f.wait_for("keys", "GOT:");
        assert!(screen.contains("GOT:Enter C-c $HOME"), "{screen}");
    }

    const DIALOG: &str = "Do you want to proceed?\n❯ 1. Yes\n  2. Yes, and don't ask again\n  3. No, and tell Claude what to do differently (esc)\nEsc to cancel";

    #[test]
    fn answer_prompt_sends_the_key_only_for_a_recognised_matching_prompt() {
        let f = Fixture::new("answer");
        let mut spec = f.sh(
            "ask",
            "printf '%s\\n' \"$1\"; read -n 1 key; echo ANSWER:$key; sleep 30",
            &[],
        );
        spec.argv.push(format!(
            "──────────\nBash command\n  Show status\n╌╌╌╌╌╌╌╌\n  git status\n╌╌╌╌╌╌╌╌\n{DIALOG}"
        ));
        f.tmux.new_session(&spec).unwrap();
        f.wait_for("ask", "Esc to cancel");

        // A different approval detail: nothing is sent.
        let other = f
            .tmux
            .answer_prompt("ask", ApprovalDecision::Once, Some("rm -rf /"))
            .unwrap();
        assert_eq!(other, AnswerOutcome::DetailMismatch);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!f.tmux.capture_pane("ask", 0).unwrap().contains("ANSWER:"));

        let sent = f
            .tmux
            .answer_prompt("ask", ApprovalDecision::Deny, Some("git status"))
            .unwrap();
        assert!(matches!(sent, AnswerOutcome::Sent { .. }));
        assert!(f.wait_for("ask", "ANSWER:").contains("ANSWER:3"));
    }

    #[test]
    fn answer_prompt_sends_nothing_when_the_screen_is_unknown() {
        let f = Fixture::new("unknown");
        f.tmux
            .new_session(&f.sh(
                "quiet",
                "echo just-a-shell; read -n 1 key; echo ANSWER:$key; sleep 30",
                &[],
            ))
            .unwrap();
        f.wait_for("quiet", "just-a-shell");
        let outcome = f
            .tmux
            .answer_prompt("quiet", ApprovalDecision::Once, None)
            .unwrap();
        assert_eq!(outcome, AnswerOutcome::NoPrompt);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!f.tmux.capture_pane("quiet", 0).unwrap().contains("ANSWER:"));
    }

    #[test]
    fn attach_argv_targets_the_exact_session_on_the_private_server() {
        let tmux = Tmux::new("srv");
        assert_eq!(
            tmux.attach_argv("s1").unwrap(),
            ["tmux", "-L", "srv", "attach-session", "-t", "=s1"]
        );
        assert!(tmux.attach_argv("a:b").is_err());
    }
}
