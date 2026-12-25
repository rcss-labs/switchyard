//! The environment of the owner's terminal, and where their own programs are (`claude`, `codex`,
//! and what they start in turn).
//!
//! A program started by launchd, systemd or ssh gets a short environment. The one the owner knows
//! is put together by their shell's start-up files, so it is read from there.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const BEGIN: &str = "__switchyard_env_begin__\n";
const END: &str = "__switchyard_env_end__\n";
/// Start-up files print little; a shell that prints without end is not listened to for ever.
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
/// The shell is asked again for a new launch and for a missing program, but not for every call.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(5);
/// What belongs to the shell that was asked, not to the owner's environment.
const OF_THE_SHELL: &[&str] = &["TERM", "PWD", "OLDPWD", "SHLVL", "_"];

type Env = BTreeMap<String, String>;

/// The server and the token that the `yumdrake` command reads.
pub const YUMDRAKE_VARIABLES: [&str; 2] = ["YUMDRAKE_SERVER", "YUMDRAKE_TOKEN"];
/// Comes with a launch whose two Yumdrake variables are Switchyard's own login, so that the
/// computer the agent starts on can tell them from stored credentials. No agent gets it.
pub const YUMDRAKE_PAIR: &str = "SWITCHYARD_YUMDRAKE_PAIR";

/// Whether an environment has a Yumdrake server or token of its own.
pub fn sets_yumdrake(env: &Env) -> bool {
    YUMDRAKE_VARIABLES
        .iter()
        .any(|name| env.get(*name).is_some_and(|value| !value.is_empty()))
}

/// Takes Switchyard's pair out of what a launch adds when the owner has either variable: a token
/// is never sent to a server it was not given for.
pub fn yield_yumdrake(owners: &Env, added: &mut Env) {
    if added.remove(YUMDRAKE_PAIR).is_some() && sets_yumdrake(owners) {
        for name in YUMDRAKE_VARIABLES {
            added.remove(name);
        }
    }
}

#[derive(Debug)]
pub struct ProgramFinder {
    home: PathBuf,
    /// The owner's shell; `None` uses only `base`.
    shell: Option<PathBuf>,
    /// The `PATH` of this process.
    base: OsString,
    timeout: Duration,
    known: Mutex<Option<Known>>,
}

struct Known {
    env: Env,
    at: Instant,
}

// Not derived: the owner's environment can hold secrets.
impl std::fmt::Debug for Known {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Known({} variables)", self.env.len())
    }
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

    /// The environment that a new terminal of the owner has now. Blocks while the shell starts.
    pub fn environment(&self) -> Env {
        self.ask(|known| known.at.elapsed() < ASK_AGAIN_AFTER)
    }

    /// What a new terminal of the owner that is opened in `folder` has now; `None` when the shell
    /// does not say. Nothing of it is kept.
    pub fn environment_in(&self, folder: &Path) -> Option<Env> {
        let Some(shell) = self.shell.as_deref() else {
            return Some(self.environment());
        };
        let said = [&["-l", "-i", "-c"][..], &["-l", "-c"]]
            .iter()
            .find_map(|flags| {
                ask_shell(shell, flags, &self.home, folder, &self.base, self.timeout)
            })?;
        Some(self.complete(said))
    }

    /// Asks the shell again now, for the agents that start later.
    pub fn refresh(&self) {
        self.ask(|_| false);
    }

    /// Where the owner's Codex keeps its things, as the last answer of the shell says: this is
    /// looked up every minute, and a shell is not started for that.
    pub fn codex_home(&self, home: &Path) -> PathBuf {
        self.folder_named("CODEX_HOME", home.join(".codex"))
    }

    /// The same for the owner's Claude Code.
    pub fn claude_home(&self, home: &Path) -> PathBuf {
        self.folder_named("CLAUDE_CONFIG_DIR", home.join(".claude"))
    }

    fn folder_named(&self, variable: &str, default: PathBuf) -> PathBuf {
        match self.ask(|_| true).get(variable) {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => default,
        }
    }

    /// [`Self::environment`] with what a launch adds to it, for a program chosen by its full path.
    /// Settings that git reads from the environment (`GIT_CONFIG_COUNT`) come after the owner's.
    pub fn environment_for(&self, program: &Path, mut added: Env) -> Env {
        let mut env = self.environment();
        yield_yumdrake(&env, &mut added);
        let count = |env: &Env| -> usize {
            env.get("GIT_CONFIG_COUNT")
                .and_then(|n| n.trim().parse().ok())
                .unwrap_or(0)
        };
        let (owners, ours) = (count(&env), count(&added));
        for (name, value) in added {
            // What the owner set about step lists stays.
            if name == switchyard_proto::CLAUDE_STEP_LISTS_VARIABLE && env.contains_key(&name) {
                continue;
            }
            let place = ["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"]
                .iter()
                .find_map(|kind| Some((*kind, name.strip_prefix(kind)?.parse::<usize>().ok()?)));
            match place {
                Some((kind, at)) => env.insert(format!("{kind}{}", owners + at), value),
                None => env.insert(name, value),
            };
        }
        if ours > 0 {
            env.insert("GIT_CONFIG_COUNT".into(), (owners + ours).to_string());
        }
        env.insert("PATH".into(), beside(env["PATH"].clone(), program));
        env
    }

    /// The owner's `PATH`, then what this process has besides. Blocks while the shell starts.
    pub fn path(&self) -> String {
        self.ask(|_| true)["PATH"].clone()
    }

    /// Absolute path of `name`. Asks the shell again when it is missing, because the owner may
    /// just have installed it.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let search =
            |env: Env| crate::tools::locate_in(name, None, Some(env["PATH"].clone().into()));
        search(self.ask(|_| true)).or_else(|| search(self.environment()))
    }

    /// Whether an agent started here can use Switchyard's Yumdrake login: the command is there,
    /// and the owner's shell sets neither variable, which would take the pair away. Blocks while
    /// the shell starts.
    pub fn takes_yumdrake(&self) -> bool {
        self.find("yumdrake").is_some() && !sets_yumdrake(&self.environment())
    }

    /// [`Self::find`] in the `PATH` that is known: the shell is not asked again for a program
    /// that is missing.
    pub fn find_known(&self, name: &str) -> Option<PathBuf> {
        let path = self.path().into();
        crate::tools::locate_in(name, None, Some(path))
    }

    /// `path()` for a program chosen by its full path: what lies beside it (such as `node`) is
    /// found as well.
    pub fn path_for(&self, program: &Path) -> String {
        beside(self.path(), program)
    }

    /// What is known when it is `good` enough, else what the shell says now. A shell that does not
    /// answer this time does not take away what it said before.
    fn ask(&self, good: impl Fn(&Known) -> bool) -> Env {
        let mut known = self.known.lock().unwrap();
        if let Some(known) = known.as_ref().filter(|k| good(k)) {
            return known.env.clone();
        }
        let said = self.shell.as_deref().and_then(|shell| {
            // zsh and bash read the files that most installers change only when interactive.
            [&["-l", "-i", "-c"][..], &["-l", "-c"]]
                .iter()
                .find_map(|flags| {
                    ask_shell(
                        shell,
                        flags,
                        &self.home,
                        &self.home,
                        &self.base,
                        self.timeout,
                    )
                })
        });
        if said.is_none() && self.shell.is_some() {
            tracing::warn!("the shell did not say its environment; using what is known");
        }
        let env = match (said, known.take()) {
            (None, Some(before)) => before.env,
            (said, _) => self.complete(said.unwrap_or_else(own_environment)),
        };
        *known = Some(Known {
            env: env.clone(),
            at: Instant::now(),
        });
        env
    }

    fn complete(&self, mut env: Env) -> Env {
        env.retain(|name, _| !OF_THE_SHELL.contains(&name.as_str()));
        env.insert("HOME".into(), self.home.to_string_lossy().into_owned());
        let mut dirs: Vec<PathBuf> = Vec::new();
        let own = [".local/bin", "bin"].map(|d| self.home.join(d));
        let theirs = env.remove("PATH").unwrap_or_default();
        let all = std::env::split_paths(&theirs)
            .chain(std::env::split_paths(&self.base))
            .chain(own);
        for dir in all.filter(|d| d.is_absolute()) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        let path = std::env::join_paths(dirs)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        env.insert("PATH".into(), path);
        env
    }
}

fn beside(path: String, program: &Path) -> String {
    match program.parent().and_then(Path::to_str) {
        Some(dir) if dir.starts_with('/') && !path.split(':').any(|p| p == dir) => {
            format!("{path}:{dir}")
        }
        _ => path,
    }
}

/// The environment of this process, without its `PATH`, which is added in its place.
fn own_environment() -> Env {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(name, _)| name != "PATH")
        .collect()
}

fn ask_shell(
    shell: &Path,
    flags: &[&str],
    home: &Path,
    folder: &Path,
    base: &OsString,
    timeout: Duration,
) -> Option<Env> {
    let mut command = Command::new(shell);
    command
        .args(flags)
        // env prints the exported values the same way in every shell; a value can have lines.
        .arg(format!(
            "echo; printf '{}'; /usr/bin/env -0; printf '{}'",
            BEGIN.replace('\n', "\\n"),
            END.replace('\n', "\\n")
        ))
        .env("HOME", home)
        .env("PATH", base)
        .env("TERM", "dumb")
        .current_dir(if folder.is_dir() {
            folder
        } else {
            Path::new("/")
        })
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
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    // Not joined: something the start-up files left running could hold the pipe open.
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let mut part = [0u8; 16 * 1024];
        while text.len() < MAX_OUTPUT_BYTES {
            match stdout.read(&mut part) {
                Ok(n) if n > 0 => text.extend_from_slice(&part[..n]),
                _ => break,
            }
            if let Some(env) = between(&text) {
                let _ = tx.send(env);
                break;
            }
        }
    });
    let env = rx.recv_timeout(timeout).ok();
    // SAFETY: the child leads a group of its own (setsid); an error only means it is gone.
    unsafe {
        libc::killpg(child.id() as i32, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    env.filter(|env| env.get("PATH").is_some_and(|p| !p.is_empty()))
}

/// The variables between the two marks, once both are there.
fn between(text: &[u8]) -> Option<Env> {
    let find = |what: &str, from: usize| {
        let what = what.as_bytes();
        let at = text[from..].windows(what.len()).position(|w| w == what)?;
        Some(from + at)
    };
    let start = find(BEGIN, 0)? + BEGIN.len();
    let end = find(END, start)?;
    let env = text[start..end].split(|b| *b == 0).filter_map(|entry| {
        let (name, value) = std::str::from_utf8(entry).ok()?.split_once('=')?;
        Some((name.to_string(), value.to_string()))
    });
    Some(env.collect())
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
    fn the_environment_is_the_one_of_a_new_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let f = finder(
            dir.path(),
            "export LINES_OF='one\ntwo=2' EMPTY= AWS_PROFILE=work; NOT_EXPORTED=1; TERM=x",
        );
        let env = f.environment();
        assert_eq!(env["LINES_OF"], "one\ntwo=2");
        assert_eq!(env["EMPTY"], "");
        assert_eq!(env["AWS_PROFILE"], "work");
        assert_eq!(env["HOME"], dir.path().join("home").display().to_string());
        for none in ["NOT_EXPORTED", "TERM", "PWD", "SHLVL", "_"] {
            assert!(!env.contains_key(none), "{none}");
        }
    }

    #[test]
    fn what_a_launch_adds_comes_after_the_owners_git_settings() {
        let dir = tempfile::tempdir().unwrap();
        let theirs = "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=a.b GIT_CONFIG_VALUE_0=c";
        let added = || {
            [
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "x.y"),
                ("GIT_CONFIG_VALUE_0", "z"),
                ("MINE", "1"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into()
        };
        let env = finder(dir.path(), theirs).environment_for(Path::new("/n/bin/x"), added());
        for (name, value) in [
            ("GIT_CONFIG_COUNT", "2"),
            ("GIT_CONFIG_KEY_0", "a.b"),
            ("GIT_CONFIG_VALUE_0", "c"),
            ("GIT_CONFIG_KEY_1", "x.y"),
            ("GIT_CONFIG_VALUE_1", "z"),
            ("MINE", "1"),
        ] {
            assert_eq!(env[name], value, "{name}");
        }
        assert!(env["PATH"].ends_with(":/n/bin"));
        let env = finder(dir.path(), "").environment_for(Path::new("/n/bin/x"), added());
        assert_eq!(env["GIT_CONFIG_KEY_0"], "x.y");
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
    #[test]
    fn the_yumdrake_login_is_of_use_where_the_command_is_and_the_shell_leaves_it_alone() {
        for (startup, of_use) in [("", true), ("export YUMDRAKE_TOKEN=own", false)] {
            let dir = tempfile::tempdir().unwrap();
            let f = finder(dir.path(), startup);
            assert!(!f.takes_yumdrake(), "{startup}");
            script(&dir.path().join("home/.local/bin/yumdrake"), "");
            assert_eq!(f.takes_yumdrake(), of_use, "{startup}");
        }
    }

    #[test]
    fn what_the_owner_set_about_step_lists_stays() {
        let dir = tempfile::tempdir().unwrap();
        let name = switchyard_proto::CLAUDE_STEP_LISTS_VARIABLE;
        let added = || Env::from([(name.to_string(), "1".to_string())]);
        let set = finder(dir.path(), &format!("export {name}=0"))
            .environment_for(Path::new("/n/bin/x"), added());
        assert_eq!(set[name], "0");
        let unset = finder(dir.path(), "").environment_for(Path::new("/n/bin/x"), added());
        assert_eq!(unset[name], "1");
    }

    #[test]
    fn the_yumdrake_pair_of_switchyard_gives_way_whole_to_a_variable_of_the_owner() {
        let dir = tempfile::tempdir().unwrap();
        let vars = |marker: bool| {
            let mut env = Env::from(YUMDRAKE_VARIABLES.map(|n| (n.to_string(), "ours".into())));
            if marker {
                env.insert(YUMDRAKE_PAIR.into(), "1".into());
            }
            env
        };
        // What the tests are run with is not the stand-in owner's. Values are never printed: they
        // could be a real token.
        let given = |startup: &str, added: Env| {
            let startup = format!("unset YUMDRAKE_SERVER YUMDRAKE_TOKEN; {startup}");
            finder(dir.path(), &startup).environment_for(Path::new("/n/bin/x"), added)
        };
        for theirs in YUMDRAKE_VARIABLES {
            let env = given(&format!("export {theirs}=theirs"), vars(true));
            for name in YUMDRAKE_VARIABLES {
                let expected = (name == theirs).then_some("theirs");
                let found = env.get(name).map(String::as_str);
                assert!(found == expected, "{theirs} is the owner's: {name}");
            }
            assert!(!env.contains_key(YUMDRAKE_PAIR));
            // Stored credentials are not the pair: they win, as every credential does.
            let env = given(&format!("export {theirs}=theirs"), vars(false));
            assert!(env[theirs] == "ours", "{theirs}");
        }
        let env = given("", vars(true));
        assert!(env["YUMDRAKE_TOKEN"] == "ours");
        assert!(!env.contains_key(YUMDRAKE_PAIR));
    }
}
