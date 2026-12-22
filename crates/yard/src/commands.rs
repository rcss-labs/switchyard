//! Command definitions and their implementations.

use crate::client::{self, CallError};
use crate::{hook, install, paths, secret_input};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::time::Duration;
use switchyard_proto::clock::Moment;
use switchyard_proto::{
    method, AgentKind, AnsweredFrom, ApprovalDecision, CreateSession, DecideApproval, Session,
    WorkspaceRequest,
};

pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_UNREACHABLE: i32 = 3;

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
    /// Approve a pending action
    Approve(ApproveArgs),
    /// Deny a pending action
    Deny {
        /// Approval id
        approval: String,
        /// Note sent back to the agent
        #[arg(long)]
        note: Option<String>,
    },
    /// Manage remote hosts
    #[command(subcommand)]
    Host(HostCommand),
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
    /// Credential helpers called by tools in an agent's environment
    #[command(subcommand)]
    Creds(CredsCommand),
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
    /// Agent: claude or codex
    #[arg(long, value_parser = parse_agent)]
    pub agent: Option<AgentKind>,
    /// Policy profile name
    #[arg(long)]
    pub policy: Option<String>,
    /// Remote host name (default: local)
    #[arg(long)]
    pub host: Option<String>,
    /// First prompt for the agent
    #[arg(long)]
    pub prompt: Option<String>,
    /// Ask the agent for a plan first
    #[arg(long, conflicts_with = "no_plan_first")]
    pub plan_first: bool,
    /// Skip the plan step
    #[arg(long)]
    pub no_plan_first: bool,
    /// Claude: let the owner follow and steer this agent from claude.ai (default: the setting)
    #[arg(long, conflicts_with = "no_remote_control")]
    pub remote_control: bool,
    /// Claude: start without Remote Control
    #[arg(long)]
    pub no_remote_control: bool,
    /// Claude: ignore the repository's own settings, CLAUDE.md and skills (so its hooks cannot run)
    #[arg(long)]
    pub isolate_project: bool,
    /// Accept that the repository's own Claude hooks and MCP servers run outside the policy
    #[arg(long)]
    pub trust_project_hooks: bool,
    /// Work on this inbox item
    #[arg(long, value_name = "ID")]
    pub source_item: Option<String>,
    /// Print the raw JSON
    #[arg(long)]
    pub json: bool,
}

fn parse_agent(s: &str) -> Result<AgentKind, String> {
    match s {
        "claude" => Ok(AgentKind::Claude),
        "codex" => Ok(AgentKind::Codex),
        _ => Err("expected claude or codex".into()),
    }
}

#[derive(Args)]
pub struct ApproveArgs {
    /// Approval id
    pub approval: String,
    /// Allow for the rest of this agent's session
    #[arg(long, conflicts_with = "always")]
    pub for_session: bool,
    /// Add an allow rule to the policy profile (asks for confirmation and admin unlock)
    #[arg(long)]
    pub always: bool,
    /// Note recorded with the decision
    #[arg(long)]
    pub note: Option<String>,
}

#[derive(Subcommand)]
pub enum ExtensionCommand {
    /// List what is installed
    List {
        /// claude or codex (default: both)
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
    /// stdin. The token is never taken from the command line. Needs admin unlock.
    Set {
        /// jira, github, slack or onepassword (the 1Password service account token)
        name: String,
    },
    /// Show which connectors have a token (never the values)
    List,
}

#[derive(Subcommand)]
pub enum HostCommand {
    /// Install the Runner on a remote Linux host over ssh, then register it (needs admin unlock)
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
    /// Choose the claude or codex that agents start with on a connected remote host (needs admin
    /// unlock)
    Set {
        name: String,
        /// Full path on that host, for example ~/tools/claude; "" finds it automatically
        #[arg(long, value_name = "PATH", required_unless_present = "codex")]
        claude: Option<String>,
        /// The same for codex
        #[arg(long, value_name = "PATH")]
        codex: Option<String>,
    },
    /// List remote hosts
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove a remote host (needs admin unlock)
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
    /// PreToolUse hook: reads the CLI's hook JSON on stdin, prints its decision.
    /// Denies if Core is unreachable, slow or returns garbage.
    Check {
        /// Switchyard session id (default: $SWITCHYARD_SESSION_ID)
        #[arg(long)]
        session: Option<String>,
        /// Seconds to wait for Core before denying (1 to 60)
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..=60))]
        timeout_secs: u64,
        /// Calling agent: claude (default) or codex. Codex cannot ask, and every error exits 2.
        #[arg(long, value_parser = parse_agent)]
        agent: Option<AgentKind>,
        /// Codex: wait this many seconds for the owner's decision on an `ask` (set in the
        /// settings of an agent that runs directly in a terminal) instead of denying to retry
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=3540))]
        wait_seconds: Option<u64>,
    },
    /// PermissionRequest hook: waits for the owner's answer in the app. Prints the answer, or
    /// nothing when the wait ended (the CLI's own dialog decides). Denies if anything goes wrong.
    Permission {
        /// Switchyard session id (default: $SWITCHYARD_SESSION_ID)
        #[arg(long)]
        session: Option<String>,
        /// Seconds to wait for the owner (the CLI's hook timeout is an hour)
        #[arg(long, default_value_t = 3540, value_parser = clap::value_parser!(u64).range(1..=3540))]
        wait_seconds: u64,
        /// Calling agent (accepted for symmetry with `check`)
        #[arg(long, value_parser = parse_agent)]
        agent: Option<AgentKind>,
    },
    /// Report an agent event (Stop, PostToolUse, ...) with the CLI's JSON on stdin. Never fails the agent.
    Event {
        /// Event name; default: hook_event_name from stdin
        event: Option<String>,
        #[arg(long)]
        session: Option<String>,
        /// Calling agent (accepted for symmetry with `check`)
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

    fn admin_token(&self) -> Result<String, Failure> {
        let result = self.call(method::ADMIN_UNLOCK, Value::Null)?;
        result
            .get("admin_token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Failure::new("Core returned no admin token"))
    }
}

fn require_session(flag: Option<String>) -> Result<String, Failure> {
    paths::session_id(flag)
        .ok_or_else(|| Failure::new("no session id: pass --session or set SWITCHYARD_SESSION_ID"))
}

/// Runs one command, writing normal output to `out`. `Hook check` handles its own failures.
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
        };
        let code = crate::run::run(&ctx, session, *take_over, true, client_id.clone())?;
        let _ = out.flush();
        std::process::exit(code)
    }
    let Some(socket) = paths::socket_path(cli.socket.clone()) else {
        // Hook check must still produce a decision.
        match cli.command {
            Command::Hook(HookCommand::Check {
                session,
                timeout_secs,
                agent,
                wait_seconds,
            }) => return hook_check(None, session, timeout_secs, agent, wait_seconds, out),
            Command::Hook(HookCommand::Permission {
                session,
                wait_seconds,
                ..
            }) => return hook_permission(None, session, wait_seconds, out),
            _ => {}
        }
        return Err(Failure::new(
            "cannot locate the Core socket: set SWITCHYARD_SOCKET",
        ));
    };
    let ctx = Ctx { socket };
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
        Command::Approve(args) => approve(&ctx, args, out),
        Command::Deny { approval, note } => {
            decide(&ctx, &approval, ApprovalDecision::Deny, note, None, out)
        }
        Command::Host(h) => host(&ctx, h, out),
        Command::Connector(c) => connector(&ctx, c, out),
        Command::Plugins(ExtensionCommand::List { agent, json }) => {
            extensions(&ctx, "plugin", agent, json, out)
        }
        Command::Skills(ExtensionCommand::List { agent, json }) => {
            extensions(&ctx, "skill", agent, json, out)
        }
        Command::Hook(HookCommand::Check {
            session,
            timeout_secs,
            agent,
            wait_seconds,
        }) => hook_check(
            Some(ctx.socket),
            session,
            timeout_secs,
            agent,
            wait_seconds,
            out,
        ),
        Command::Hook(HookCommand::Permission {
            session,
            wait_seconds,
            ..
        }) => hook_permission(Some(ctx.socket), session, wait_seconds, out),
        Command::Hook(HookCommand::Event { event, session, .. }) => {
            hook_event(&ctx, event, session, out)
        }
        Command::Creds(CredsCommand::Aws { session, binding }) => {
            creds_aws(&ctx, session, binding, out)
        }
        Command::Creds(CredsCommand::Git { operation, session }) => {
            creds_git(&ctx, operation, session, out)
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
        name: args.name,
        workspace,
        source_item_id: args.source_item,
        agent: args.agent,
        policy: args.policy,
        host: args.host,
        first_prompt: args.prompt,
        plan_first: match (args.plan_first, args.no_plan_first) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        },
        remote_control: match (args.remote_control, args.no_remote_control) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        },
        overrides: Default::default(),
        isolate_project: args.isolate_project.then_some(true),
        trust_project_hooks: args.trust_project_hooks.then_some(true),
        extra_folders: Vec::new(),
    };
    let result = ctx.call(
        method::SESSIONS_CREATE,
        serde_json::to_value(&request).unwrap_or(Value::Null),
    )?;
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
    let result = ctx.call(method::SESSIONS_LIST, Value::Null)?;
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

fn approve(ctx: &Ctx, args: ApproveArgs, out: &mut dyn Write) -> Result<(), Failure> {
    let (decision, token) = if args.always {
        confirm_always()?;
        (ApprovalDecision::Always, Some(ctx.admin_token()?))
    } else if args.for_session {
        (ApprovalDecision::Session, None)
    } else {
        (ApprovalDecision::Once, None)
    };
    decide(ctx, &args.approval, decision, args.note, token, out)
}

/// `--always` changes a policy, so a person must confirm at a terminal.
fn confirm_always() -> Result<(), Failure> {
    if !std::io::stdin().is_terminal() {
        return Err(Failure::new(
            "--always needs an interactive terminal for confirmation",
        ));
    }
    eprint!("This adds a permanent allow rule to the policy profile. Type 'always' to confirm: ");
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|e| Failure::new(e.to_string()))?;
    if answer.trim() != "always" {
        return Err(Failure::new("not confirmed"));
    }
    Ok(())
}

fn decide(
    ctx: &Ctx,
    approval: &str,
    decision: ApprovalDecision,
    note: Option<String>,
    admin_token: Option<String>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let request = DecideApproval {
        id: approval.to_string(),
        decision,
        answered_from: AnsweredFrom::Terminal,
        note,
        admin_token,
        open_folder: false,
    };
    ctx.call(
        method::APPROVALS_DECIDE,
        serde_json::to_value(&request).unwrap_or(Value::Null),
    )?;
    let word = serde_json::to_value(decision)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    writeln!(out, "{approval}: {word}").map_err(io_failure)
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
            let token = ctx.admin_token()?;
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
            let mut params = json!({"name": name, "ssh_target": ssh_target, "admin_token": token});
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
        } => {
            let known = ctx.call(method::HOSTS_LIST, Value::Null)?;
            let target = known
                .as_array()
                .into_iter()
                .flatten()
                .find(|h| h.get("name").and_then(Value::as_str) == Some(name.as_str()))
                .and_then(|h| h.get("ssh_target").and_then(Value::as_str))
                .ok_or_else(|| Failure::new(format!("there is no host {name}")))?;
            let token = ctx.admin_token()?;
            let mut params = json!({"name": name, "ssh_target": target, "admin_token": token});
            for (key, path) in [("claude_path", claude), ("codex_path", codex)] {
                if let Some(path) = path {
                    params[key] = json!(path);
                }
            }
            let host = ctx.call(method::HOSTS_ADD, params)?;
            if host.get("claude_path").and_then(Value::as_str).is_none() {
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
            let token = ctx.admin_token()?;
            let mut params = json!({"name": name, "admin_token": token});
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
                writeln!(out, "{:<14} {}", name, if set { "set" } else { "not set" })
                    .map_err(io_failure)?;
            }
            Ok(())
        }
        ConnectorCommand::Set { name } => {
            let token =
                secret_input::read_secret(&format!("Token for {name}: ")).map_err(Failure::new)?;
            let admin = ctx.admin_token()?;
            ctx.call(
                method::CONNECTORS_SET_TOKEN,
                json!({"name": name, "token": token, "admin_token": admin}),
            )?;
            writeln!(out, "{name} token stored").map_err(io_failure)
        }
    }
}

/// How long after its wait for the owner a hook ends at the latest, whatever Core does.
const HELD_MARGIN: Duration = Duration::from_secs(10);

fn hook_check(
    socket: Option<PathBuf>,
    session: Option<String>,
    timeout_secs: u64,
    agent: Option<AgentKind>,
    wait_seconds: Option<u64>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let timeout = Duration::from_secs(timeout_secs);
    let session = paths::session_id(session);
    if agent == Some(AgentKind::Codex) {
        // The whole decision runs against one deadline, stdin, the check and the wait included. A
        // hook that is cut off by Codex lets the call go on, so this one always ends first, by
        // blocking: 50 s before the hour of a hook that waits.
        let started = Moment::now();
        let wait = wait_seconds.map(Duration::from_secs);
        let limit = wait.map_or(timeout + Duration::from_secs(15), |w| w + HELD_MARGIN);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let stdin = hook::read_stdin_capped(std::io::stdin());
            let _ = tx.send(hook::codex_check(
                stdin,
                session,
                socket.as_deref(),
                timeout,
                wait.map(|w| (started, w)),
            ));
        });
        let outcome = hook::receive_within(&rx, started, limit).unwrap_or_else(|| {
            eprintln!("Switchyard policy check failed: hook check did not finish in time");
            hook::CodexOutcome {
                stdout: None,
                exit_code: 2,
            }
        });
        if let Some(value) = &outcome.stdout {
            if writeln!(out, "{value}").and_then(|_| out.flush()).is_err() {
                std::process::exit(2);
            }
        }
        if outcome.exit_code != 0 {
            std::process::exit(outcome.exit_code);
        }
        return Ok(());
    }
    // The whole decision runs against one deadline, stdin included.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdin = hook::read_stdin_capped(std::io::stdin());
        let _ = tx.send(hook::decide(stdin, session, socket.as_deref(), timeout));
    });
    let decision = rx
        .recv_timeout(timeout + Duration::from_secs(1))
        .unwrap_or_else(|_| Err("hook check did not finish in time".to_string()));
    let decision = match decision {
        Ok(v) => hook::verdict_output(&v),
        Err(e) => hook::deny_output(&e),
    };
    // Exit 0 with the decision on stdout; Claude Code applies it. If stdout is gone there is no
    // way to answer, so exit 2, which Claude Code treats as a block.
    if let Err(e) = writeln!(out, "{decision}").and_then(|_| out.flush()) {
        eprintln!("yard: cannot write the hook decision: {e}");
        std::process::exit(2);
    }
    Ok(())
}

/// The `PermissionRequest` hook. Prints the owner's answer, nothing when the wait ended, and a
/// denial when anything at all went wrong (including a Core that stopped answering).
fn hook_permission(
    socket: Option<PathBuf>,
    session: Option<String>,
    wait_seconds: u64,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let started = Moment::now();
    let wait = Duration::from_secs(wait_seconds);
    let session = paths::session_id(session);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdin = hook::read_stdin_capped(std::io::stdin());
        let _ = tx.send(hook::permission(
            stdin,
            session,
            socket.as_deref(),
            (started, wait),
        ));
    });
    let printed = hook::receive_within(&rx, started, wait + HELD_MARGIN)
        .unwrap_or_else(|| Some(hook::permission_deny_output("Core did not answer in time")));
    if let Some(value) = printed {
        if let Err(e) = writeln!(out, "{value}").and_then(|_| out.flush()) {
            eprintln!("yard: cannot write the hook decision: {e}");
            std::process::exit(2);
        }
    }
    Ok(())
}

/// Prints nothing, unless Core holds the owner's message back.
fn hook_event(
    ctx: &Ctx,
    event: Option<String>,
    session: Option<String>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    // Event reporting is best effort and must never fail or slow the agent.
    let report = || -> Result<Value, String> {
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
        // Codex ends these two hooks after 3 s. Core has the event once it is sent, and its answer
        // says nothing here.
        let limit = match event.as_str() {
            "SessionEnd" | "Interrupt" => Duration::from_secs(2),
            _ => Duration::from_secs(5),
        };
        let params = json!({"session_id": session_id, "event": event, "payload": payload});
        client::call(&ctx.socket, method::HOOK_EVENT, params, limit, 1 << 20)
            .map_err(|e| e.to_string())
    };
    match report() {
        Ok(result) => {
            if let Some(reason) = result.get("block").and_then(Value::as_str) {
                let _ = writeln!(out, "{}", json!({"decision": "block", "reason": reason}))
                    .and_then(|_| out.flush());
            }
        }
        Err(e) => eprintln!("yard: hook event not delivered: {e}"),
    }
    Ok(())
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
