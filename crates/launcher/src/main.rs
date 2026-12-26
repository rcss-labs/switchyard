//! `switchyard-launcher`: answers the search of KRunner and GNOME from Core. D-Bus starts it
//! while the owner searches; it ends when it has not been called for a while.

mod core;
mod gnome;
mod idle;
mod krunner;
mod open;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const NAME: &str = "com.rcsslabs.switchyard.Launcher";
const IDLE: Duration = Duration::from_secs(60);
/// For calls that the bus sent before it took the name back.
const LAST_CALLS: Duration = Duration::from_millis(100);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match serve().await {
        Ok(()) | Err(zbus::Error::NameTaken) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("switchyard-launcher: the session bus: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn serve() -> zbus::Result<()> {
    let idle_after = std::env::var("SWITCHYARD_LAUNCHER_IDLE_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(IDLE, Duration::from_millis);
    let asker = Arc::new(core::Asker::new(yard::paths::socket_path(None)));
    let idle = Arc::new(idle::Idle::default());
    let connection = zbus::connection::Builder::session()?
        .serve_at(
            "/krunner",
            krunner::Runner::new(asker.clone(), idle.clone()),
        )?
        .serve_at("/search", gnome::Provider::new(asker, idle.clone()))?
        // zbus takes a name from its owner unless told not to
        .replace_existing_names(false)
        .allow_name_replacements(false)
        .name(NAME)?
        .build()
        .await?;
    idle.wait(idle_after).await;
    // after this the bus starts a new helper for the next call
    connection.release_name(NAME).await?;
    idle.wait(LAST_CALLS).await;
    connection.graceful_shutdown().await;
    Ok(())
}
