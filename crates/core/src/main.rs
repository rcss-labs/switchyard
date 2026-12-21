use std::sync::Arc;
use switchyard_core::api::NotIntegrated;
use switchyard_core::bus::EventBus;
use switchyard_core::paths::socket_path;
use switchyard_core::server::{Server, ServerConfig};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "switchyard-core: the Switchyard daemon\n\nListens on $SWITCHYARD_SOCKET, else the platform default (see docs/api.md).\nStops on SIGINT or SIGTERM."
        );
        return;
    }
    let Some(path) = socket_path() else {
        eprintln!("switchyard-core: cannot work out the socket path; set SWITCHYARD_SOCKET");
        std::process::exit(1);
    };
    let server = match Server::bind(
        ServerConfig::new(path.clone()),
        Arc::new(NotIntegrated),
        EventBus::new(),
    ) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("switchyard-core: {e}");
            std::process::exit(1);
        }
    };
    tracing::info!(socket = %path.display(), "listening");
    let handle = server.shutdown_handle();
    tokio::spawn(async move {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
        handle.shutdown();
    });
    server.run().await;
    tracing::info!("stopped");
}
