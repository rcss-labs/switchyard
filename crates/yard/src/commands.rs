//! Command definitions and their implementations.

use crate::client::{self, CallError};
use crate::{hook, install, paths, secret_input};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;
use switchyard_proto::kinds::Answers;
use switchyard_proto::{
    error_code, kinds, method, AgentKind, CreateSession, ListAgents, OpenAgent, Session,
    WorkspaceRequest,
};

pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_UNREACHABLE: i32 = 3;
/// What was given does not fit.
pub const EXIT_USAGE: i32 = 2;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE: usize = 32 << 20;

#[derive(Parser)]
#[command(
    name = "yard",
    version,
    about = "Command line for Switchyard Core",
    long_about = "Command line for Switchyard Core.\n\nTalks to Core over its Unix socket: $SWITCHYARD_SOCKET, else the platform default.\nExit codes: 0 success, 1 failure, 2 usage error, 3 Core unreachable."
)]
pub struct Cli {
    /// Core socket path (default: $SWITCHYARD_SOCKET or the platform default)
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Move an agent to this terminal (resumes it here)
    Attach {
        /// Session id
        session: String,
    },
    /// Run an agent's CLI in this terminal. Started by Switchyard's terminals, not by hand
    Run {
        /// Session id
        session: String,
        /// On a remote host: claim the launch from the Runner instead of Core
        #[arg(long)]
        host: bool,
        /// Stop the agent where it runs now and resume it here
        #[arg(long)]
        take_over: bool,
        /// The window this terminal belongs to (default: SWITCHYARD_CLIENT_ID)
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Start a new agent session
    New(NewArgs),
    /// List sessions
    List {
        /// Print the raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Manage remote hosts
    #[command(subcommand)]
    Host(HostCommand),
    /// The plan that the owner sees in Switchyard: state it, and say where a step stands
    #[command(subcommand)]
    Plan(crate::plan::PlanCommand),
    /// Routines: agents that start by themselves at set times; you can propose one
    #[command(subcommand)]
    Routine(crate::routine::RoutineCommand),
    /// What Switchyard sends about your agents to your collector
    #[command(subcommand)]
    Telemetry(crate::telemetry::TelemetryCommand),
    /// List the plugins of the agent CLIs
    #[command(subcommand)]
    Plugins(ExtensionCommand),
    /// List the skills of the agent CLIs
    #[command(subcommand)]
    Skills(ExtensionCommand),
    /// Store the tokens Core uses to reach Jira, GitHub, Slack and 1Password
    #[command(subcommand)]
    Connector(ConnectorCommand),
    /// Entry points called by agent CLIs
    #[command(subcommand)]
    Hook(HookCommand),
    /// Claude Code's status line in an agent of Switchyard: your own line, unchanged
    Statusline {
        /// Session id
        #[arg(long)]
        session: Option<String>,
    },
    /// Credential helpers called by tools in an agent's environment
    #[command(subcommand)]
    Creds(CredsCommand),
    /// The servers the user gave this agent
    Servers {
        /// Session id (default: $SWITCHYARD_SESSION_ID)
        #[arg(long, global = true)]
        session: Option<String>,
        /// Print the raw JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<ServersCommand>,
    },
    /// Run a command on one of this agent's servers, by its name
    Connect(crate::connect::ConnectArgs),
    /// Run one read-only statement on one of this agent's databases, by its name
    Query(crate::query::QueryArgs),
    /// Print a stopped OpenCode session's conversation as JSON lines, from a server started for it
    #[command(hide = true)]
    Conversation {
        /// OpenCode's program
        #[arg(long)]
        opencode: String,
        /// Session id
        #[arg(long)]
        id: String,
    },
}

#[derive(Subcommand)]
pub enum ServersCommand {
    /// Open the desktop of an RDP server (the app runs this)
    Open { id: String },
    /// Called by `ssh` once the login worked
    #[command(hide = true)]
    LoggedIn { id: String, attempt: String },
    /// Called by `ssh`: report the offered host key, print the accepted one
    #[command(hide = true)]
    HostKey {
        id: String,
        attempt: String,
        asked: String,
        key_type: String,
        key: String,
    },
}

#[derive(Args)]
pub struct NewArgs {
    /// Session name
    #[arg(long)]
    pub name: Option<String>,
    /// New git worktree of this repository
    #[arg(long, value_name = "PATH", conflicts_with_all = ["folder", "scratch"])]
    pub repo: Option<String>,
    /// Branch for the worktree (default: derived from the name)
    #[arg(long, requires = "repo")]
    pub branch: Option<String>,
    /// Base branch for the worktree
    #[arg(long, requires = "repo")]
    pub base: Option<String>,
    /// Run in an existing folder as it is, with no worktree
    #[arg(long, value_name = "PATH", conflicts_with = "scratch")]
    pub folder: Option<String>,
    /// Empty scratch folder (the default when no workspace is given)
    #[arg(long)]
    pub scratch: bool,
    /// Agent: claude, codex or opencode
    #[arg(long, value_parser = parse_agent)]
    pub agent: Option<AgentKind>,
    /// Remote host name (default: local; inside an agent, the host of that agent)
    #[arg(long)]
    pub host: Option<String>,
    /// First prompt for the agent
    #[arg(long)]
    pub prompt: Option<String>,
    /// Claude: let the owner follow and steer this agent from claude.ai (default: the setting)
    #[arg(long, conflicts_with = "no_remote_control")]
    pub remote_control: bool,
    /// Claude: start without Remote Control
    #[arg(long)]
    pub no_remote_control: bool,
    /// Work on this inbox item
    #[arg(long, value_name = "ID")]
    pub source_item: Option<String>,
    /// Print the raw JSON
    #[arg(long)]
    pub json: bool,
}

fn parse_agent(s: &str) -> Result<AgentKind, String> {
    AgentKind::ALL
        .iter()
        .copied()
        .find(|&kind| kinds::of(kind).wire == s)
        .ok_or_else(|| "expected claude, codex or opencode".into())
}

#[derive(Subcommand)]
pub enum ExtensionCommand {
    /// List what is installed
    List {
        /// claude, codex or opencode (default: all that have skills)
        #[arg(long, value_parser = parse_agent)]
        agent: Option<AgentKind>,
        /// Print the raw JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum ConnectorCommand {
    /// Set a connector's token: read from a no-echo prompt on a terminal, else one line from
    /// stdin. The token is never taken from the command line.
    Set {
        /// jira, github, slack, onepassword (the 1Password service account token), yumdrake
        /// (your own token, for the Inbox) or yumdrake_agents (the one agents get)
        name: String,
    },
    /// Show which connectors are set up (never a token). AWS has no token: it is connected in
    /// the app, with your SSO profiles.
    List,
}

#[derive(Subcommand)]
pub enum HostCommand {
    /// Install the Runner on a remote Linux host over ssh, then register it
    Add {
        /// Short name: lowercase letters, digits, hyphens
        name: String,
        /// ssh destination, for example user@host
        ssh_target: String,
        /// Only register the host. The Runner must already be installed there, as
        /// ~/.local/bin/switchyard-runner; nothing is copied or started
        #[arg(long)]
        no_install: bool,
    },
    /// Choose the claude, codex or opencode that agents start with on a connected remote host
    Set {
        name: String,
        /// Full path on that host, for example ~/tools/claude; "" finds it automatically
        #[arg(long, value_name = "PATH", required_unless_present_any = ["codex", "opencode"])]
        claude: Option<String>,
        /// The same for codex
        #[arg(long, value_name = "PATH")]
        codex: Option<String>,
        /// The same for opencode
        #[arg(long, value_name = "PATH")]
        opencode: Option<String>,
    },
    /// List remote hosts
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove a remote host
    Remove {
        name: String,
        /// Also forget the agents of a host that never comes back. Only while it is not
        /// connected; nothing is touched on that computer
        #[arg(long)]
        drop_agents: bool,
    },
}

#[derive(Subcommand)]
pub enum HookCommand {
    /// Report an agent event (Stop, PostToolUse, ...) with the CLI's JSON on stdin. Never fails, and
    /// prints nothing but the owner's answer to a permission request of Claude, which it waits for.
    Event {
        /// Event name; default: hook_event_name from stdin
        event: Option<String>,
        #[arg(long)]
        session: Option<String>,
        /// Calling agent
        #[arg(long, value_parser = parse_agent)]
        agent: Option<AgentKind>,
    },
}

#[derive(Subcommand)]
pub enum CredsCommand {
    /// AWS credential_process: prints only the credentials JSON on stdout
    Aws {
        /// Switchyard session id (default: $SWITCHYARD_SESSION_ID)
        #[arg(long)]
        session: Option<String>,
        /// Credential binding name
        #[arg(long)]
        binding: String,
    },
    /// git credential helper: reads key=value lines on stdin
    Git {
        /// get, store or erase
        operation: String,
        #[arg(long)]
        session: Option<String>,
    },
}

/// A failed command: message for stderr plus exit code.
#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub code: i32,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: EXIT_FAILURE,
        }
    }
}

impl From<CallError> for Failure {
    fn from(e: CallError) -> Self {
        let code = if matches!(e, CallError::Unreachable(_) | CallError::Timeout) {
            EXIT_UNREACHABLE
        } else {
            EXIT_FAILURE
        };
        Failure {
            message: e.to_string(),
            code,
        }
    }
}

pub struct Ctx {
    pub socket: PathBuf,
    /// `--session` of `yard servers` and `yard connect`; it wins over `SWITCHYARD_SESSION_ID`.
    pub session: Option<String>,
}

impl Ctx {
    fn call(&self, method: &str, params: Value) -> Result<Value, Failure> {
        Ok(client::call(
            &self.socket,
            method,
            params,
            DEFAULT_TIMEOUT,
            MAX_RESPONSE,
        )?)
    }

    /// Inside an agent the call says who asks: on a host that is the only way Core takes it.
    /// Outside one, with a Core that does not know the method, and with an id that Core's own
    /// socket does not know, `otherwise` is called. A Runner of a host that knows neither method
    /// is too old.
    fn call_as_agent(
        &self,
        as_agent: impl FnOnce(String) -> (&'static str, Value),
        otherwise: (&str, Value),
    ) -> Result<Value, Failure> {
        let Some(session) = paths::session_id(None) else {
            return self.call(otherwise.0, otherwise.1);
        };
        let ask = |method: &str, params| {
            client::call(&self.socket, method, params, DEFAULT_TIMEOUT, MAX_RESPONSE)
        };
        let (method, params) = as_agent(session);
        let answer = match ask(method, params) {
            Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => {
                ask(otherwise.0, otherwise.1)
            }
            // A terminal left from a removed session keeps its id. Core's own socket takes the
            // plain call all the same; a host's link relays none, and then the id is at fault.
            Err(CallError::Rpc(e))
                if e.code == error_code::NOT_FOUND && e.message == "session not found" =>
            {
                match ask(otherwise.0, otherwise.1) {
                    Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => {
                        return Err(Failure::new(
                            "SWITCHYARD_SESSION_ID points to a session this Switchyard does \
                             not have",
                        ))
                    }
                    answer => answer,
                }
            }
            answer => answer,
        };
        match answer {
            Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => Err(Failure::new(
                "Switchyard or its Runner on this host needs an update",
            )),
            answer => Ok(answer?),
        }
    }
}

fn require_session(flag: Option<String>) -> Result<String, Failure> {
    paths::session_id(flag)
        .ok_or_else(|| Failure::new("no session id: pass --session or set SWITCHYARD_SESSION_ID"))
}

/// Runs one command, writing normal output to `out`.
pub fn run(cli: Cli, out: &mut dyn Write) -> Result<(), Failure> {
    // On a host the launch comes from the Runner, never from Core: no Core socket is needed, and
    // a plain ssh login often has none to find.
    if let Command::Run {
        session,
        host: true,
        take_over,
        client_id,
    } = &cli.command
    {
        let ctx = Ctx {
            socket: paths::socket_path(cli.socket.clone()).unwrap_or_default(),
            session: None,
        };
        let code = crate::run::run(&ctx, session, *take_over, true, client_id.clone())?;
        let _ = out.flush();
        std::process::exit(code)
    }
    if let Command::Conversation { opencode, id } = &cli.command {
        let code = crate::conversation::run(opencode, id, out);
        let _ = out.flush();
        std::process::exit(code)
    }
    // Prints the owner's status line with or without a Core.
    if let Command::Statusline { session } = &cli.command {
        let socket = paths::socket_path(cli.socket.clone());
        let config = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")));
        let input = crate::statusline::read_input();
        crate::statusline::run(socket.as_deref(), session.clone(), &input, config, out);
        return Ok(());
    }
    let Some(socket) = paths::socket_path(cli.socket.clone()) else {
        return Err(Failure::new(
            "cannot locate the Core socket: set SWITCHYARD_SOCKET",
        ));
    };
    let ctx = Ctx {
        socket,
        session: None,
    };
    match cli.command {
        Command::Attach { session } => attach(&ctx, &session),
        Command::Run {
            session,
            host,
            take_over,
            client_id,
        } => {
            let code = crate::run::run(&ctx, &session, take_over, host, client_id)?;
            let _ = out.flush();
            std::process::exit(code)
        }
        Command::New(args) => new_session(&ctx, args, out),
        Command::List { json } => list(&ctx, json, out),
        Command::Host(h) => host(&ctx, h, out),
        Command::Connector(c) => connector(&ctx, c, out),
        Command::Plugins(ExtensionCommand::List { agent, json }) => {
            extensions(&ctx, "plugin", agent, json, out)
        }
        Command::Skills(ExtensionCommand::List { agent, json }) => {
            extensions(&ctx, "skill", agent, json, out)
        }
        Command::Hook(HookCommand::Event {
            event,
            session,
            agent,
        }) => {
            hook_event(&ctx, event, session, agent, out);
            Ok(())
        }
        Command::Statusline { .. } | Command::Conversation { .. } => Ok(()),
        Command::Plan(command) => crate::plan::run(&ctx.socket, command, require_session, out),
        Command::Routine(command) => crate::routine::run(&ctx.socket, command, out),
        Command::Telemetry(command) => crate::telemetry::run(&ctx.socket, command, out),
        Command::Creds(CredsCommand::Aws { session, binding }) => {
            creds_aws(&ctx, session, binding, out)
        }
        Command::Creds(CredsCommand::Git { operation, session }) => {
            creds_git(&ctx, operation, session, out)
        }
        Command::Servers {
            session,
            json,
            command,
        } => match command {
            None => crate::servers::list(&ctx, &require_session(session)?, json, out),
            Some(ServersCommand::Open { id }) => {
                let session = require_session(session)?;
                let code = crate::rdp_open::open(&ctx, &session, &id);
                let _ = out.flush();
                std::process::exit(code)
            }
            Some(ServersCommand::LoggedIn { id, attempt }) => {
                crate::servers::logged_in(&ctx, &id, &attempt);
                Ok(())
            }
            Some(ServersCommand::HostKey {
                id,
                attempt,
                asked,
                key_type,
                key,
            }) => {
                crate::servers::host_key(&ctx, &id, &attempt, &asked, &key_type, &key, out);
                Ok(())
            }
        },
        Command::Connect(args) => {
            let _ = out.flush();
            std::process::exit(crate::connect::run(&ctx, args))
        }
        Command::Query(args) => {
            let _ = out.flush();
            std::process::exit(crate::query::run(&ctx, args))
        }
    }
}

fn io_failure(e: std::io::Error) -> Failure {
    Failure::new(format!("write failed: {e}"))
}

fn attach(ctx: &Ctx, session: &str) -> Result<(), Failure> {
    // The agent moves to this terminal: stop it where it runs, resume it here.
    let code = crate::run::run(ctx, session, true, false, None)?;
    std::process::exit(code);
}

fn new_session(ctx: &Ctx, args: NewArgs, out: &mut dyn Write) -> Result<(), Failure> {
    let workspace = match (args.repo, args.folder) {
        (Some(repo_path), _) => WorkspaceRequest::Worktree {
            repo_path,
            branch: args.branch,
            base_branch: args.base,
        },
        (None, Some(path)) => WorkspaceRequest::Folder { path },
        (None, None) => WorkspaceRequest::Scratch,
    };
    let request = CreateSession {
        bundles: Default::default(),
        name: args.name,
        workspace,
        source_item_id: args.source_item,
        agent: args.agent,
        host: args.host,
        first_prompt: args.prompt,
        remote_control: match (args.remote_control, args.no_remote_control) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        },
        attachments: Vec::new(),
    };
    let result = ctx.call_as_agent(
        |opener| {
            let asked = OpenAgent {
                opener,
                session: request.clone(),
            };
            (method::AGENTS_OPEN, json!(asked))
        },
        (method::SESSIONS_CREATE, json!(request)),
    )?;
    if let Ok(session) = serde_json::from_value::<Session>(result.clone()) {
        if let Some(sentence) = kinds::of(session.agent).asks_less {
            let _ = writeln!(std::io::stderr(), "{sentence}");
        }
    }
    if args.json {
        return writeln!(out, "{result}").map_err(io_failure);
    }
    let session: Session = serde_json::from_value(result)
        .map_err(|e| Failure::new(format!("unexpected session: {e}")))?;
    writeln!(
        out,
        "{}  {}  {}",
        session.id,
        state_name(&session),
        session.name
    )
    .map_err(io_failure)
}

fn state_name(s: &Session) -> String {
    serde_json::to_value(s.state)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn list(ctx: &Ctx, as_json: bool, out: &mut dyn Write) -> Result<(), Failure> {
    let result = ctx.call_as_agent(
        |opener| (method::AGENTS_LIST, json!(ListAgents { opener })),
        (method::SESSIONS_LIST, Value::Null),
    )?;
    if as_json {
        return writeln!(out, "{result}").map_err(io_failure);
    }
    let sessions: Vec<Session> = serde_json::from_value(result)
        .map_err(|e| Failure::new(format!("unexpected session list: {e}")))?;
    writeln!(
        out,
        "{:<38} {:<22} {:<13} {:<10} NAME",
        "ID", "STATE", "HOST", "AGENT"
    )
    .map_err(io_failure)?;
    for s in sessions {
        let agent = serde_json::to_value(s.agent)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        writeln!(
            out,
            "{:<38} {:<22} {:<13} {:<10} {}",
            s.id,
            state_name(&s),
            s.host,
            agent,
            s.name
        )
        .map_err(io_failure)?;
    }
    Ok(())
}

fn host(ctx: &Ctx, command: HostCommand, out: &mut dyn Write) -> Result<(), Failure> {
    match command {
        HostCommand::Add {
            name,
            ssh_target,
            no_install,
        } => {
            if !install::valid_target(&ssh_target) {
                return Err(Failure::new("the ssh target must look like user@host"));
            }
            // Everything that can be refused is asked before the host is touched.
            let known = ctx.call(method::HOSTS_LIST, Value::Null)?;
            let existing = known
                .as_array()
                .into_iter()
                .flatten()
                .find(|h| h.get("name").and_then(Value::as_str) == Some(name.as_str()));
            let updating = match existing {
                Some(h) if h.get("ssh_target").and_then(Value::as_str) == Some(ssh_target.as_str()) => true,
                Some(h) => {
                    return Err(Failure::new(format!(
                        "the name {name} belongs to {}, not {ssh_target}: choose another name, or remove it first with `yard host remove {name}`",
                        h.get("ssh_target").and_then(Value::as_str).unwrap_or("another host")
                    )))
                }
                None => false,
            };
            // Core presents this key to the host's Runner; the host keeps only its hash.
            let mut installed = None;
            let link_key = if no_install {
                None
            } else {
                let key = switchyard_proto::linkkey::generate()
                    .map_err(|e| Failure::new(format!("no random numbers: {e}")))?;
                let env = install::InstallEnv::from_env().map_err(Failure::new)?;
                if updating {
                    eprintln!("yard: {name} is known: updating its Runner");
                }
                eprintln!(
                    "yard: if this stops half way, run the same command again: it puts the host right"
                );
                installed = Some(
                    install::install_runner(
                        &env,
                        &ssh_target,
                        &switchyard_proto::linkkey::sha256_hex(key.as_bytes()),
                        &mut |m| eprintln!("yard: {m}"),
                    )
                    .map_err(Failure::new)?,
                );
                Some(key)
            };
            let mut params = json!({"name": name, "ssh_target": ssh_target});
            if let Some(key) = link_key {
                params["link_key"] = json!(key);
            }
            let host = match ctx.call(method::HOSTS_ADD, params) {
                Ok(host) => host,
                Err(e) => {
                    // Core still holds the old key: the host must keep the old Runner and key too.
                    if let Some(done) = &installed {
                        done.undo(&mut |m| eprintln!("yard: {m}"));
                    }
                    return Err(e);
                }
            };
            if let Some(done) = &installed {
                done.finish();
            }
            writeln!(
                out,
                "{} {}",
                if updating { "updated" } else { "added" },
                host.get("name").and_then(Value::as_str).unwrap_or(&name)
            )
            .map_err(io_failure)
        }
        HostCommand::Set {
            name,
            claude,
            codex,
            opencode,
        } => {
            let known = ctx.call(method::HOSTS_LIST, Value::Null)?;
            let target = known
                .as_array()
                .into_iter()
                .flatten()
                .find(|h| h.get("name").and_then(Value::as_str) == Some(name.as_str()))
                .and_then(|h| h.get("ssh_target").and_then(Value::as_str))
                .ok_or_else(|| Failure::new(format!("there is no host {name}")))?;
            let mut params = json!({"name": name, "ssh_target": target});
            let chosen = [
                ("claude_path", claude),
                ("codex_path", codex),
                ("opencode_path", opencode),
            ];
            for (key, path) in &chosen {
                if let Some(path) = path {
                    params[*key] = json!(path);
                }
            }
            let host = ctx.call(method::HOSTS_ADD, params)?;
            let ignored = chosen.iter().any(|(key, path)| {
                path.is_some() && host.get(*key).and_then(Value::as_str).is_none()
            });
            if ignored {
                return Err(Failure::new(
                    "nothing was changed: the Switchyard that runs here is older than this yard \
                     and cannot choose programs for a host. Update it first",
                ));
            }
            writeln!(out, "{name}: used from the next start of an agent").map_err(io_failure)
        }
        HostCommand::List { json } => {
            let hosts = ctx.call(method::HOSTS_LIST, Value::Null)?;
            if json {
                return writeln!(out, "{hosts}").map_err(io_failure);
            }
            writeln!(out, "{:<20} {:<14} TARGET", "NAME", "STATUS").map_err(io_failure)?;
            for h in hosts.as_array().into_iter().flatten() {
                let field = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("-").to_string();
                writeln!(
                    out,
                    "{:<20} {:<14} {}",
                    field("name"),
                    field("status"),
                    field("ssh_target")
                )
                .map_err(io_failure)?;
            }
            Ok(())
        }
        HostCommand::Remove { name, drop_agents } => {
            let mut params = json!({"name": name});
            if drop_agents {
                params["drop_agents"] = json!(true);
            }
            ctx.call(method::HOSTS_REMOVE, params)?;
            match drop_agents {
                true => writeln!(out, "removed {name} and forgot its agents"),
                false => writeln!(out, "removed {name}"),
            }
            .map_err(io_failure)
        }
    }
}

fn extensions(
    ctx: &Ctx,
    kind: &str,
    agent: Option<AgentKind>,
    as_json: bool,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let params = match agent {
        Some(a) => json!({"agent": a}),
        None => json!({}),
    };
    let all = ctx.call(method::EXTENSIONS_LIST, params)?;
    let wanted: Vec<&Value> = all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e.get("kind").and_then(Value::as_str) == Some(kind))
        .collect();
    if as_json {
        return writeln!(
            out,
            "{}",
            Value::Array(wanted.into_iter().cloned().collect())
        )
        .map_err(io_failure);
    }
    writeln!(
        out,
        "{:<8} {:<10} {:<28} {:<8} DESCRIPTION",
        "AGENT", "SCOPE", "NAME", "STATE"
    )
    .map_err(io_failure)?;
    for e in wanted {
        let field = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("-").to_string();
        let state = if e.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
            "enabled"
        } else {
            "disabled"
        };
        let runs = e
            .get("runs_code")
            .and_then(Value::as_array)
            .is_some_and(|r| !r.is_empty());
        let description: String = field("description").chars().take(60).collect();
        writeln!(
            out,
            "{:<8} {:<10} {:<28} {:<8} {}{}",
            field("agent"),
            field("scope"),
            field("name"),
            state,
            description,
            if runs { "  [runs code]" } else { "" }
        )
        .map_err(io_failure)?;
    }
    Ok(())
}

fn connector(ctx: &Ctx, command: ConnectorCommand, out: &mut dyn Write) -> Result<(), Failure> {
    match command {
        ConnectorCommand::List => {
            let list = ctx.call(method::CONNECTORS_LIST, Value::Null)?;
            for c in list.as_array().into_iter().flatten() {
                let name = c.get("name").and_then(Value::as_str).unwrap_or("?");
                let set = c.get("is_set").and_then(Value::as_bool).unwrap_or(false);
                writeln!(out, "{:<16} {}", name, if set { "set" } else { "not set" })
                    .map_err(io_failure)?;
            }
            Ok(())
        }
        ConnectorCommand::Set { name } => {
            let token =
                secret_input::read_secret(&format!("Token for {name}: ")).map_err(Failure::new)?;
            ctx.call(
                method::CONNECTORS_SET_TOKEN,
                json!({"name": name, "token": token}),
            )?;
            writeln!(out, "{name} token stored").map_err(io_failure)
        }
    }
}

/// Best effort: an agent goes on as if this hook were not there, whatever happens here.
fn hook_event(
    ctx: &Ctx,
    event: Option<String>,
    session: Option<String>,
    agent: Option<AgentKind>,
    out: &mut dyn Write,
) {
    let report = || -> Result<(), String> {
        let session_id = paths::session_id(session).ok_or("no session id")?;
        let bytes = hook::read_stdin_capped(std::io::stdin())?;
        let payload: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let event = event
            .or_else(|| {
                payload
                    .get("hook_event_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .filter(|e| !e.is_empty())
            .ok_or("no event name")?;
        // Codex ends these two hooks after 3 s. Core has the event once it is sent.
        let limit = match event.as_str() {
            "SessionEnd" | "Interrupt" => Duration::from_secs(2),
            _ => Duration::from_secs(5),
        };
        // Only an agent answered through its hook shows its dialog while the hook runs, so only
        // such a hook may wait.
        let waits = agent.is_some_and(|a| kinds::of(a).abilities.answers == Answers::Hook)
            && event == "PermissionRequest";
        if waits {
            hook::watch_for_termination();
        }
        let mut params = json!({"session_id": session_id, "event": event, "payload": payload});
        // The run of the CLI that reports it: Core drops what a run that is over says.
        if let Some(run_id) = std::env::var(switchyard_proto::rpc::RUN_ID_VARIABLE)
            .ok()
            .filter(|run_id| !run_id.is_empty())
        {
            params["run_id"] = json!(run_id);
        }
        let heard = client::call(&ctx.socket, method::HOOK_EVENT, params, limit, 1 << 20)
            .map_err(|e| e.to_string())?;
        let question = heard.get("question_id").and_then(Value::as_str);
        if let Some(question) = question.filter(|_| waits) {
            if let Some(answer) = hook::wait_for_answer(&ctx.socket, &session_id, question) {
                writeln!(out, "{answer}").map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    };
    if let Err(e) = report() {
        eprintln!("yard: hook event not delivered: {e}");
    }
}

const AWS_FIELDS: [&str; 5] = [
    "Version",
    "AccessKeyId",
    "SecretAccessKey",
    "SessionToken",
    "Expiration",
];

/// Keeps only the fields `credential_process` defines and checks the required ones are there.
pub fn aws_credential_output(result: &Value) -> Result<Value, Failure> {
    let obj = result
        .as_object()
        .ok_or_else(|| Failure::new("Core returned no credentials"))?;
    let text = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    if obj.get("Version").and_then(Value::as_u64) != Some(1)
        || !text("AccessKeyId")
        || !text("SecretAccessKey")
    {
        return Err(Failure::new("Core returned malformed credentials"));
    }
    let filtered: serde_json::Map<String, Value> = obj
        .iter()
        .filter(|(k, _)| AWS_FIELDS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(Value::Object(filtered))
}

fn creds_aws(
    ctx: &Ctx,
    session: Option<String>,
    binding: String,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let session_id = require_session(session)?;
    let result = ctx.call(
        method::CREDS_AWS,
        json!({"session_id": session_id, "binding": binding}),
    )?;
    let credentials = aws_credential_output(&result)?;
    // Nothing but the JSON on stdout.
    writeln!(out, "{credentials}").map_err(io_failure)
}

fn creds_git(
    ctx: &Ctx,
    operation: String,
    session: Option<String>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    if !matches!(operation.as_str(), "get" | "store" | "erase") {
        return Err(Failure::new("operation must be get, store or erase"));
    }
    let session_id = require_session(session)?;
    let mut input = Vec::new();
    std::io::stdin()
        .take(64 << 10)
        .read_to_end(&mut input)
        .map_err(|e| Failure::new(format!("could not read stdin: {e}")))?;
    let input =
        String::from_utf8(input).map_err(|_| Failure::new("credential input is not UTF-8"))?;
    let result = ctx.call(
        method::CREDS_GIT,
        json!({"session_id": session_id, "operation": operation, "input": input}),
    )?;
    let output = result.get("output").and_then(Value::as_str).unwrap_or("");
    write!(out, "{output}").map_err(io_failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yard_takes_the_agent_words_of_the_table() {
        for row in kinds::built() {
            let kind = parse_agent(row.wire).unwrap();
            assert_eq!(kinds::of(kind).wire, row.wire);
        }
        assert_eq!(
            parse_agent("aider"),
            Err("expected claude, codex or opencode".into())
        );
    }
}
