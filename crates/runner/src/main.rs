use std::sync::Arc;
use switchyard_runner::ops::{LocalBackend, OpExecutor};
use switchyard_runner::server::{default_dir, Runner, RunnerConfig};
use tokio::sync::watch;

/// Ends the agents that an earlier version of the Runner started in tmux. Whatever is left of
/// them is swept like any other leftover before a session's next launch. Returns why some may
/// still work.
async fn end_old_agents(agents: std::path::PathBuf) -> Option<String> {
    use switchyard_proto::oldtmux::{end_old_server, OldServer};
    let name = std::env::var("SWITCHYARD_TMUX_SERVER").unwrap_or_else(|_| "switchyard".into());
    let base = std::env::var_os("TMUX_TMPDIR")
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| "/tmp".into());
    // SAFETY: getuid has no preconditions.
    let folder = format!("tmux-{}", unsafe { libc::getuid() });
    let socket = std::path::Path::new(&base).join(folder).join(name);
    let ended = tokio::task::spawn_blocking(move || {
        end_old_server(&socket, Some(&agents), std::time::Duration::from_secs(5))
    })
    .await;
    let why = match ended {
        Ok(OldServer::None) => return None,
        Ok(OldServer::Ended) => {
            eprintln!("switchyard-runner: ended the agents of an earlier version");
            return None;
        }
        Ok(OldServer::Unknown(why)) => why,
        Err(_) => "it could not be asked",
    };
    eprintln!("switchyard-runner: an earlier version's agents: {why}");
    Some(why.to_string())
}

const USAGE: &str = "switchyard-runner: remote execution component for Switchyard Core

Usage:
  switchyard-runner [serve]   run the daemon (control and agent sockets)
  switchyard-runner bridge    copy stdin/stdout to the control socket (used by Core over ssh)
  switchyard-runner --help

Sockets live in $SWITCHYARD_RUNNER_DIR, else $XDG_RUNTIME_DIR/switchyard-runner.
Agents on this host reach Core through agent.sock; set SWITCHYARD_SOCKET to it.
`yard run --host` claims its launch on run.sock in the same directory.";

fn main() {
    // Invoked through a symlink named `yard`: behave as the CLI (hooks and credential
    // helpers on a remote host).
    let invoked_as_yard = std::env::args_os()
        .next()
        .and_then(|a| std::path::Path::new(&a).file_name().map(|n| n == "yard"))
        .unwrap_or(false);
    if invoked_as_yard {
        yard::cli_main();
    }
    run();
}

#[tokio::main]
async fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let arg = std::env::args().nth(1);
    let code = match arg.as_deref() {
        None | Some("serve") => serve().await,
        Some("bridge") => {
            let dir = default_dir();
            match switchyard_runner::bridge::run(&dir.join("control.sock")).await {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("switchyard-runner: bridge: {e}");
                    1
                }
            }
        }
        Some("--help") | Some("-h") | Some("help") => {
            println!("{USAGE}");
            0
        }
        Some(other) => {
            eprintln!("switchyard-runner: unknown command {other}\n\n{USAGE}");
            2
        }
    };
    std::process::exit(code);
}

async fn serve() -> i32 {
    let mut config = RunnerConfig::in_dir(&default_dir());
    // The hash of Core's link key, installed by `yard host add` where a reboot keeps it.
    config.auth = match std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".local/share/switchyard/runner-link.hash"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        Some(hash) => switchyard_runner::server::LinkAuth::KeyHash(hash),
        None => switchyard_runner::server::LinkAuth::Refuse,
    };
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let yard = home.join(".local/bin/yard");
    let sockets = switchyard_runner::agents::AgentSockets::new(
        default_dir(),
        config.expected_uid,
        config.upstream_timeout,
    );
    let programs = Arc::new(switchyard_runner::programs::ProgramFinder::from_env(&home));
    config.programs = Some(programs.clone());
    config.sweeper = Arc::new(switchyard_runner::runs::MarkerSweeper::new(
        default_dir().join("agents"),
    ));
    let facts = switchyard_runner::host::runner_facts(&home, &default_dir());
    let backend = LocalBackend::new(home)
        .with_facts(facts)
        .with_programs(programs)
        .with_agent_socket(config.agent_socket.clone())
        .with_agent_sockets(sockets.clone())
        .with_yard(yard);
    let executor = Arc::new(OpExecutor(Arc::new(backend)));
    // Before the first Core can offer a launch.
    config.old_agents = end_old_agents(default_dir().join("agents")).await;
    let runner = match Runner::bind_with(config, executor, sockets) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("switchyard-runner: {e}");
            return 1;
        }
    };
    let (tx, rx) = watch::channel(false);
    tokio::spawn(async move {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
        let _ = tx.send(true);
    });
    runner.run(rx).await;
    0
}
