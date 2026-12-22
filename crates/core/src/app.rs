//! Wires the server, engine and host links together.

use crate::bus::EventBus;
use crate::config::CoreConfig;
use crate::engine::Engine;
use crate::remote::HostLinks;
use crate::server::{Server, ServerConfig, ShutdownHandle};
use std::sync::Arc;
use switchyard_intake::HttpClient;
use switchyard_runner::link::{CoreIdentity, LinkTimings};
use switchyard_runner::ssh::SshOptions;
use switchyard_secrets::Broker;
use switchyard_store::Store;

pub struct CoreHandle {
    pub engine: Arc<Engine>,
    pub bus: EventBus,
    shutdown: ShutdownHandle,
    task: tokio::task::JoinHandle<()>,
}

impl CoreHandle {
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.shutdown.clone()
    }

    /// Stops serving and waits for the server task. Running agents keep running.
    pub async fn stop(self) {
        self.shutdown.shutdown();
        let _ = self.task.await;
    }

    pub async fn wait(self) {
        let _ = self.task.await;
    }
}

pub async fn start(
    config: CoreConfig,
    store: Arc<Store>,
    broker: Arc<Broker>,
    http: Arc<dyn HttpClient>,
) -> Result<CoreHandle, String> {
    let bus = EventBus::new();
    let engine = Engine::new(config.clone(), store, broker, http, bus.clone());
    let server = Server::bind(
        ServerConfig::new(config.socket_path.clone()),
        engine.clone(),
        bus.clone(),
    )
    .map_err(|e| e.to_string())?;
    let ssh = SshOptions {
        program: config.ssh_binary.to_string_lossy().into_owned(),
        ..SshOptions::default()
    };
    engine.set_dispatcher(server.dispatcher());
    engine.set_links(Arc::new(
        HostLinks::new(server.dispatcher(), LinkTimings::default(), ssh)
            .with_key_dir(config.data_dir.join("hosts"))
            .with_identity(CoreIdentity {
                core_id: crate::remote::stored_core_id(&config.data_dir),
                // Protocol 2 has no tmux operations.
                protocol: if config.direct_terminal { 2 } else { 1 },
            }),
    ));
    engine.start().await.map_err(|e| e.message)?;
    let shutdown = server.shutdown_handle();
    let task = tokio::spawn(server.run());
    Ok(CoreHandle {
        engine,
        bus,
        shutdown,
        task,
    })
}
