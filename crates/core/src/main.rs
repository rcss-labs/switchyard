use std::os::unix::fs::DirBuilderExt;
use std::sync::Arc;
use switchyard_core::config::CoreConfig;
use switchyard_intake::ReqwestClient;
use switchyard_secrets::{Broker, SystemRunner};
use switchyard_store::Store;

fn fatal(message: impl std::fmt::Display) -> ! {
    eprintln!("switchyard-core: {message}");
    std::process::exit(1);
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "switchyard-core: the Switchyard daemon\n\n\
             Environment: SWITCHYARD_SOCKET, SWITCHYARD_DATA_DIR, SWITCHYARD_TMUX_SERVER,\n\
             SWITCHYARD_CLAUDE and SWITCHYARD_CODEX (agent executables). tmux and yard are found\n\
             beside this executable first, then on PATH.\nStops on SIGINT or SIGTERM."
        );
        return;
    }
    let config = CoreConfig::from_env().unwrap_or_else(|e| fatal(e));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&config.data_dir)
        .unwrap_or_else(|e| fatal(format!("cannot create {}: {e}", config.data_dir.display())));
    // Starting the owner's shell can take a second; the first agent should not wait for it.
    let programs = config.programs.clone();
    std::thread::spawn(move || programs.path());
    let store = Arc::new(Store::open(config.db_path()).unwrap_or_else(|e| fatal(e)));
    let mut broker = Broker::new(Arc::new(SystemRunner));
    // `none` keeps test runs of the real binary away from the owner's keychain.
    if std::env::var("SWITCHYARD_SECRET_STORE").as_deref() != Ok("none") {
        broker = broker.with_system_keychain();
    }
    let broker = Arc::new(broker);
    let http = Arc::new(ReqwestClient::new().unwrap_or_else(|e| fatal(e)));
    let handle = switchyard_core::app::start(config.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| fatal(e));
    tracing::info!(socket = %config.socket_path.display(), "listening");
    let stop = handle.shutdown_handle();
    tokio::spawn(async move {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
        stop.shutdown();
    });
    handle.wait().await;
    tracing::info!("stopped");
}
