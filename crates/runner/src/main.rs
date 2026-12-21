use std::sync::Arc;
use switchyard_runner::ops::{LocalBackend, OpExecutor};
use switchyard_workspace::tmux::Tmux;
use switchyard_runner::server::{default_dir, Runner, RunnerConfig};
use tokio::sync::watch;

const USAGE: &str = "switchyard-runner: remote execution component for Switchyard Core

Usage:
  switchyard-runner [serve]   run the daemon (control and agent sockets)
  switchyard-runner bridge    copy stdin/stdout to the control socket (used by Core over ssh)
  switchyard-runner --help

Sockets live in $SWITCHYARD_RUNNER_DIR, else $XDG_RUNTIME_DIR/switchyard-runner.
Agents on this host reach Core through agent.sock; set SWITCHYARD_SOCKET to it.";

#[tokio::main]
async fn main() {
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
    let config = RunnerConfig::in_dir(&default_dir());
    let server_name = std::env::var("SWITCHYARD_TMUX_SERVER").unwrap_or_else(|_| "switchyard".into());
    let mut tmux = Tmux::new(server_name);
    if let Some(path) = switchyard_runner::tools::locate("tmux") {
        tmux = tmux.with_binary(path.to_string_lossy());
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let executor = Arc::new(OpExecutor(Arc::new(LocalBackend::new(tmux, home))));
    let runner = match Runner::bind(config, executor) {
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
