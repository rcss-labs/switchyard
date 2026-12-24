//! Questions about what an agent gets: fixed programs with fixed arguments, run in the agent's
//! folder with the environment an agent starts with. Only what a parser takes out leaves this
//! module: no value of a variable, no command line and no output of a program.

use crate::programs::ProgramFinder;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{
    Account, AwsAccount, AwsState, FoundTool, GitIdentity, GithubAccount, KubeAccount, ToolRow,
    Toolbox, ToolboxPath, ToolboxState, VariableRow,
};

type Env = BTreeMap<String, String>;

const LIMIT: Duration = Duration::from_secs(5);
const MAX_OUTPUT: usize = 64 * 1024;
const STS_LIMIT: Duration = Duration::from_secs(10);
/// The tools whose versions are compared, besides the agent's own and the owner's names.
const TOOLS: &[&str] = &[
    "git",
    "gh",
    "node",
    "npm",
    "pnpm",
    "yarn",
    "python3",
    "pip3",
    "uv",
    "cargo",
    "rustc",
    "go",
    "java",
    "mvn",
    "gradle",
    "ruby",
    "docker",
    "kubectl",
    "helm",
    "terraform",
    "aws",
    "gcloud",
    "az",
    "jq",
    "rg",
    "make",
];
/// Questions that run at the same time, on the whole computer.
const AT_ONCE: usize = 4;

/// The environment an agent starts with. Its values stay where it is asked.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct AskEnv {
    /// The whole of it, where it is known: an agent of this computer that was started.
    #[serde(default)]
    pub whole: Option<Env>,
    /// Else what Switchyard adds to the owner's own.
    #[serde(default)]
    pub added: Env,
    /// The agent's program, whose folder is on the agent's `PATH`: its name or full path.
    #[serde(default)]
    pub program: Option<String>,
}

/// Names only.
impl std::fmt::Debug for AskEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&String> = match &self.whole {
            Some(whole) => whole.keys().collect(),
            None => self.added.keys().collect(),
        };
        write!(f, "AskEnv({names:?})")
    }
}

impl AskEnv {
    fn resolve(&self, programs: &ProgramFinder) -> Env {
        if let Some(whole) = &self.whole {
            return whole.clone();
        }
        let program = self.program.as_deref().and_then(|name| match name {
            path if path.contains('/') => Some(path.into()),
            name => programs.find(name),
        });
        match program {
            Some(program) => programs.environment_for(&program, self.added.clone()),
            None => {
                let mut env = programs.environment();
                env.extend(self.added.clone());
                env
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "about", rename_all = "snake_case")]
pub enum Question {
    Account {
        /// Also Kubernetes, GitHub, git and Docker; without it only AWS.
        local: bool,
        /// Send `sts get-caller-identity`.
        sts: bool,
        /// The AWS profiles that Switchyard gives the agent.
        roles: Vec<String>,
    },
    Toolbox {
        /// Names that the owner added.
        extra: Vec<String>,
        /// Where a variable comes from, for those Switchyard adds.
        sources: BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    pub cwd: String,
    pub env: AskEnv,
    pub question: Question,
}

/// The answer as JSON: an [`Account`] or a [`Toolbox`].
pub fn answer(ask: &Ask, programs: &ProgramFinder) -> serde_json::Result<Value> {
    let env = ask.env.resolve(programs);
    let cwd = Path::new(&ask.cwd);
    match &ask.question {
        Question::Account { local, sts, roles } => {
            serde_json::to_value(account(&env, cwd, *local, *sts, roles))
        }
        Question::Toolbox { extra, sources } => {
            let terminal = programs.environment_in(cwd);
            serde_json::to_value(toolbox(&env, terminal.as_ref(), cwd, ask, extra, sources))
        }
    }
}

/// Whether the name of a variable says that its value is a secret.
fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "KEY", "CREDENTIAL"]
        .iter()
        .any(|part| name.contains(part))
}

fn looks_like_a_token(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
    let prefixes = [
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "sk-",
        "xox",
        "eyJ",
    ];
    let key = word.len() == 20 && (word.starts_with("AKIA") || word.starts_with("ASIA"));
    key || word.len() >= 12 && prefixes.iter().any(|p| word.starts_with(p))
        || word.len() >= 32
            && word.bytes().all(|b| b.is_ascii_alphanumeric())
            && word.bytes().any(|b| b.is_ascii_digit())
            && word.bytes().any(|b| b.is_ascii_alphabetic())
}

/// A line with what looks like a token left out.
pub fn without_tokens(text: &str) -> String {
    shown(text, &Default::default(), 1000)
}

/// A text of a program as it may be shown: its first line, without control characters, without the
/// secrets of the environment or what looks like a token, and not long.
fn shown(text: &str, env: &Env, most: usize) -> String {
    let mut line: String = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    for (name, value) in env {
        if value.len() >= 6 && secret_name(name) && line.contains(value.as_str()) {
            line = line.replace(value.as_str(), "...");
        }
    }
    let words: Vec<&str> = line
        .split(' ')
        .map(|w| if looks_like_a_token(w) { "..." } else { w })
        .collect();
    words.join(" ").chars().take(most).collect()
}

/// A text that is there.
fn some(text: &str, env: &Env) -> Option<String> {
    Some(shown(text, env, 200)).filter(|v| !v.is_empty())
}

/// What the program printed, when it ran to a good end.
fn good(env: &Env, cwd: &Path, name: &str, args: &[&str]) -> Option<String> {
    match run(env, cwd, name, args, LIMIT) {
        Outcome::Said(said) if said.ok => Some(said.stdout),
        _ => None,
    }
}

fn account(env: &Env, cwd: &Path, local: bool, sts: bool, roles: &[String]) -> Account {
    let mut account = Account {
        read_at: Utc::now(),
        aws: aws(env, cwd, sts, roles),
        kube: None,
        github: None,
        git: None,
        docker_context: None,
        computer: String::new(),
        notes: Vec::new(),
    };
    if local {
        account.kube = kube(env, cwd);
        account.github = github(env, cwd);
        let config = |key: &str| some(&good(env, cwd, "git", &["config", key])?, env);
        let (name, email) = (config("user.name"), config("user.email"));
        account.git = (name.is_some() || email.is_some()).then_some(GitIdentity { name, email });
        account.docker_context =
            good(env, cwd, "docker", &["context", "show"]).and_then(|said| some(&said, env));
    }
    account
}

/// Only when the environment names AWS at all.
fn aws(env: &Env, cwd: &Path, sts: bool, roles: &[String]) -> Option<AwsAccount> {
    let named_here = [
        "AWS_PROFILE",
        "AWS_DEFAULT_PROFILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_ROLE_ARN",
    ]
    .iter()
    .any(|name| env.get(*name).is_some_and(|v| !v.is_empty()));
    if !named_here && roles.is_empty() {
        return None;
    }
    let mut env = env.clone();
    // Without a profile or keys of its own, the first one of Switchyard is asked about.
    if !named_here {
        env.insert("AWS_PROFILE".into(), roles[0].clone());
    }
    let mut aws = AwsAccount {
        state: AwsState::NotAsked,
        account: None,
        principal: None,
        region: None,
        profile: None,
        source: None,
        asked_at: None,
    };
    let list = match run(&env, cwd, "aws", &["configure", "list"], LIMIT) {
        Outcome::NoTool => {
            aws.state = AwsState::NoTool;
            return Some(aws);
        }
        Outcome::Said(said) => said.stdout,
        Outcome::NoAnswer => String::new(),
    };
    // Only these two rows are read: the others hold parts of the keys.
    let row = |name: &str| {
        list.lines().find_map(|line| {
            let rest = line.trim_start().strip_prefix(name)?;
            let rest = rest.strip_prefix([' ', ':'])?;
            let rest = rest.trim_start_matches([' ', ':']);
            if rest.starts_with("<not set>") {
                return None;
            }
            some(rest.split_whitespace().next()?, &env)
        })
    };
    (aws.profile, aws.region) = (row("profile"), row("region"));
    if aws.profile.is_none() {
        aws.profile = env.get("AWS_PROFILE").and_then(|p| some(p, &env));
    }
    if !sts {
        return Some(aws);
    }
    let args = ["sts", "get-caller-identity", "--output", "json"];
    aws.state = match run(&env, cwd, "aws", &args, STS_LIMIT) {
        Outcome::NoTool => AwsState::NoTool,
        Outcome::NoAnswer => AwsState::NoAnswer,
        Outcome::Said(said) if said.ok => {
            // Two named fields and nothing else.
            let json: Value = serde_json::from_str(&said.stdout).unwrap_or_default();
            aws.account = json["Account"]
                .as_str()
                .filter(|a| a.len() == 12 && a.bytes().all(|b| b.is_ascii_digit()))
                .map(str::to_string);
            aws.principal = json["Arn"]
                .as_str()
                .and_then(principal)
                .and_then(|p| some(&p, &env));
            match aws.account {
                Some(_) => AwsState::Known,
                None => AwsState::NoAnswer,
            }
        }
        Outcome::Said(said) => {
            let why = said.stderr.to_ascii_lowercase();
            if why.contains("expired") || why.contains("sso login") {
                AwsState::Expired
            } else if why.contains("credentials") {
                AwsState::NoCredentials
            } else {
                AwsState::NoAnswer
            }
        }
    };
    Some(aws)
}

/// The role or user of an ARN, without the name of the session.
fn principal(arn: &str) -> Option<String> {
    let resource = arn.splitn(6, ':').nth(5)?;
    let mut parts = resource.split('/');
    let kind = parts.next()?;
    match kind {
        "assumed-role" => parts.next(),
        _ => parts.next_back().or(Some(kind)),
    }
    .map(str::to_string)
}

fn kube(env: &Env, cwd: &Path) -> Option<KubeAccount> {
    let args = ["config", "view", "--minify", "-o", "json"];
    let said: Value = serde_json::from_str(&good(env, cwd, "kubectl", &args)?).ok()?;
    let context = &said["contexts"][0]["context"];
    let named = |v: &Value| some(v.as_str()?, env);
    Some(KubeAccount {
        context: named(&said["current-context"])?,
        cluster: named(&context["cluster"]),
        namespace: named(&context["namespace"]),
    })
}

/// The login of the host of the folder's remote, else of github.com, else the first.
fn github(env: &Env, cwd: &Path) -> Option<GithubAccount> {
    let logins = github_logins(env, cwd);
    let remote = good(env, cwd, "git", &["remote", "get-url", "origin"]).unwrap_or_default();
    let of = |wanted: &dyn Fn(&str) -> bool| logins.iter().find(|(host, _)| wanted(host));
    let (host, login) = of(&|host| remote.contains(host))
        .or_else(|| of(&|host| host == "github.com"))
        .or_else(|| logins.first())?;
    Some(GithubAccount {
        login: some(login, env)?,
        host: some(host, env)?,
        source: None,
    })
}

/// `(host, login)` of the active login of each host.
fn github_logins(env: &Env, cwd: &Path) -> Vec<(String, String)> {
    let args = ["auth", "status", "--json", "hosts"];
    let Outcome::Said(asked) = run(env, cwd, "gh", &args, LIMIT) else {
        return Vec::new();
    };
    if let Ok(json) = serde_json::from_str::<Value>(&asked.stdout) {
        let hosts = json["hosts"].as_object().into_iter().flatten();
        return hosts
            .filter_map(|(host, logins)| {
                let used = logins.as_array()?.iter().find(|l| l["active"] == true)?;
                Some((host.clone(), used["login"].as_str()?.to_string()))
            })
            .collect();
    }
    // An older `gh` says it in words only. The line with the token is never taken.
    let Outcome::Said(said) = run(env, cwd, "gh", &["auth", "status"], LIMIT) else {
        return Vec::new();
    };
    said.stdout
        .lines()
        .chain(said.stderr.lines())
        .filter_map(|line| {
            let (_, rest) = line.split_once("Logged in to ")?;
            let mut words = rest.split_whitespace();
            let host = words.next()?;
            // "account NAME", and "as NAME" before that.
            let login = words.nth(1)?;
            Some((host.to_string(), login.to_string()))
        })
        .collect()
}

fn version_args(name: &str) -> &'static [&'static str] {
    match name {
        "go" => &["version"],
        "java" => &["-version"],
        "kubectl" => &["version", "--client"],
        "helm" => &["version", "--short"],
        _ => &["--version"],
    }
}

fn tool(env: &Env, cwd: &Path, name: &str) -> Option<FoundTool> {
    let path = found(env, name)?.to_string_lossy().into_owned();
    let (version, problem) = match run(env, cwd, name, version_args(name), LIMIT) {
        Outcome::Said(said) if said.ok => {
            let text = match said.stdout.trim().is_empty() {
                true => &said.stderr,
                false => &said.stdout,
            };
            (Some(shown(text, env, 100)).filter(|v| !v.is_empty()), None)
        }
        Outcome::NoAnswer => (None, Some("no answer in 5 seconds".into())),
        _ => (None, Some("it did not say its version".into())),
    };
    Some(FoundTool {
        path,
        version,
        problem,
    })
}

fn toolbox(
    agent: &Env,
    terminal: Option<&Env>,
    cwd: &Path,
    ask: &Ask,
    extra: &[String],
    sources: &BTreeMap<String, String>,
) -> Toolbox {
    let own = ask
        .env
        .program
        .as_deref()
        .and_then(|p| p.rsplit('/').next());
    let mut names: Vec<&str> = TOOLS.to_vec();
    for name in own.into_iter().chain(extra.iter().map(String::as_str)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    // `run` itself keeps to `AT_ONCE`, so each name may have a thread.
    let tools = std::thread::scope(|scope| {
        let asked: Vec<_> = names
            .iter()
            .map(|name| {
                scope.spawn(move || {
                    let mine = tool(agent, cwd, name);
                    let theirs = terminal.and_then(|env| tool(env, cwd, name));
                    let differs = terminal.is_some()
                        && match (&mine, &theirs) {
                            (Some(a), Some(b)) => a.path != b.path || a.version != b.version,
                            (a, b) => a.is_some() != b.is_some(),
                        };
                    (mine.is_some() || theirs.is_some()).then(|| ToolRow {
                        name: name.to_string(),
                        agent: mine,
                        terminal: theirs,
                        differs,
                    })
                })
            })
            .collect();
        asked
            .into_iter()
            .filter_map(|t| t.join().ok().flatten())
            .collect()
    });
    let entries = |env: &Env| -> Vec<String> {
        let path = env.get("PATH").map(String::as_str).unwrap_or_default();
        path.split(':')
            .filter(|p| !p.is_empty())
            .map(|p| shown(p, env, 400))
            .collect()
    };
    // The names only: the values are compared here and dropped.
    let variables = agent
        .iter()
        .map(|(name, value)| {
            let theirs = terminal.map(|env| env.get(name));
            VariableRow {
                name: shown(name, &Env::new(), 200),
                source: Some(
                    sources
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| "from your shell".into()),
                ),
                differs: matches!(theirs, Some(Some(other)) if other != value),
                only_agent: matches!(theirs, Some(None)),
            }
        })
        .collect();
    let notes = match terminal {
        Some(_) => Vec::new(),
        None => vec!["Your shell did not say what your terminal has.".into()],
    };
    Toolbox {
        state: ToolboxState::Ready,
        read_at: Some(Utc::now()),
        tools,
        path: ToolboxPath {
            agent: entries(agent),
            terminal: terminal.map(entries).unwrap_or_default(),
        },
        variables,
        notes,
    }
}

/// What a program said. It goes to a parser and is dropped.
struct Said {
    ok: bool,
    stdout: String,
    stderr: String,
}

enum Outcome {
    NoTool,
    NoAnswer,
    Said(Said),
}

/// One of the `AT_ONCE` places; free again when dropped.
struct Place;

static TAKEN: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl Place {
    fn take() -> Place {
        let mut taken = TAKEN.0.lock().unwrap_or_else(|e| e.into_inner());
        while *taken >= AT_ONCE {
            taken = TAKEN.1.wait(taken).unwrap_or_else(|e| e.into_inner());
        }
        *taken += 1;
        Place
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *TAKEN.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        TAKEN.1.notify_one();
    }
}

/// Where `name` is in the `PATH` of this environment.
fn found(env: &Env, name: &str) -> Option<std::path::PathBuf> {
    let path = env.get("PATH")?;
    crate::tools::locate_in(name, None, Some(path.clone().into()))
}

/// Runs `program` in `cwd` with exactly this environment, without a terminal, so that nothing can
/// wait for the owner; what would open a browser is told that there is none.
fn run(env: &Env, cwd: &Path, name: &str, args: &[&str], limit: Duration) -> Outcome {
    let Some(program) = found(env, name) else {
        return Outcome::NoTool;
    };
    let _place = Place::take();
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env)
        // An agent's mark would count the question among the agent's own processes.
        .env_remove("SWITCHYARD_SESSION_ID")
        .env("BROWSER", "/usr/bin/false")
        .env("AWS_PAGER", "")
        .env("AWS_CLI_AUTO_PROMPT", "off")
        .env("GH_PAGER", "cat")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(if cwd.is_dir() { cwd } else { Path::new("/") })
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    switchyard_proto::process::close_inherited_fds(&mut command);
    // SAFETY: setsid(2) is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let Ok(mut child) = command.spawn() else {
        return Outcome::NoAnswer;
    };
    let out = child.stdout.take().map(collect);
    let err = child.stderr.take().map(collect);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => break None,
        }
    };
    // What it left running goes too: the child leads a group of its own.
    // SAFETY: the group of a child that this function started.
    unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
    let _ = child.kill();
    let _ = child.wait();
    let Some(status) = status else {
        return Outcome::NoAnswer;
    };
    let text = |from: Option<Collected>| from.map(Collected::text).unwrap_or_default();
    Outcome::Said(Said {
        ok: status.success(),
        stdout: text(out),
        stderr: text(err),
    })
}

struct Collected {
    bytes: std::sync::Arc<Mutex<Vec<u8>>>,
    done: std::sync::mpsc::Receiver<()>,
}

impl Collected {
    fn text(self) -> String {
        // A pipe can stay open for as long as something in the background holds it.
        let _ = self.done.recv_timeout(Duration::from_millis(500));
        let bytes = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn collect(mut from: impl Read + Send + 'static) -> Collected {
    let bytes = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (finished, done) = std::sync::mpsc::channel();
    let into = bytes.clone();
    std::thread::spawn(move || {
        let mut part = [0; 8192];
        while let Ok(n @ 1..) = from.read(&mut part) {
            let mut into = into.lock().unwrap_or_else(|e| e.into_inner());
            let room = MAX_OUTPUT.saturating_sub(into.len());
            into.extend_from_slice(&part[..n.min(room)]);
        }
        let _ = finished.send(());
    });
    Collected { bytes, done }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tool(dir: &Path, name: &str, script: &str) -> Env {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env::from([("PATH".into(), format!("{}:/usr/bin:/bin", dir.display()))])
    }

    fn said(outcome: Outcome) -> Said {
        match outcome {
            Outcome::Said(said) => said,
            _ => panic!("no answer"),
        }
    }

    #[test]
    fn a_question_runs_in_the_folder_with_that_environment_and_without_the_agents_mark() {
        let d = tempfile::tempdir().unwrap();
        let mut env = tool(
            d.path(),
            "ask",
            "pwd; echo \"$GIVEN|$SWITCHYARD_SESSION_ID|$HOME|$BROWSER\"; echo no >&2; exit 3",
        );
        env.insert("GIVEN".into(), "yes".into());
        env.insert("SWITCHYARD_SESSION_ID".into(), "s1".into());
        let folder = d.path().join("work");
        std::fs::create_dir(&folder).unwrap();
        let said = said(run(&env, &folder, "ask", &[], LIMIT));
        let lines: Vec<&str> = said.stdout.lines().collect();
        assert!(lines[0].ends_with("/work"), "{lines:?}");
        assert_eq!(lines[1], "yes|||/usr/bin/false");
        assert_eq!((said.ok, said.stderr.trim()), (false, "no"));
    }

    #[test]
    fn a_question_has_no_terminal_a_time_limit_and_a_limit_of_output() {
        let d = tempfile::tempdir().unwrap();
        let env = tool(d.path(), "hang", "read line; sleep 30 & sleep 30");
        let started = Instant::now();
        assert!(matches!(
            run(&env, d.path(), "hang", &[], Duration::from_millis(300)),
            Outcome::NoAnswer
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
        let env = tool(d.path(), "tty", "exec </dev/tty");
        assert!(!said(run(&env, d.path(), "tty", &[], LIMIT)).ok);
        let env = tool(d.path(), "much", "head -c 500000 /dev/zero");
        let said = said(run(&env, d.path(), "much", &[], LIMIT));
        assert_eq!((said.ok, said.stdout.len()), (true, MAX_OUTPUT));
        assert!(matches!(
            run(&env, d.path(), "nowhere", &[], LIMIT),
            Outcome::NoTool
        ));
    }
}
