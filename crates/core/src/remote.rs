//! Remote hosts: one supervised Runner link per host, with that host's scope applied to
//! everything the Runner sends back. See `docs/remote.md`.

use crate::api::Scope;
use crate::dispatch::{Dispatcher, ScopedHandler};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{Event, Host, HostStatus, RpcError};
use switchyard_runner::link::{supervise, LinkHandle, LinkStatus, LinkTimings};
use switchyard_runner::ssh::{Connector, SshConnector, SshOptions, SshTargetError};

struct Entry {
    ssh_target: String,
    handle: LinkHandle,
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("invalid ssh target: {0}")]
    Target(#[from] SshTargetError),
    #[error("host {0} already exists")]
    Exists(String),
}

pub struct HostLinks {
    dispatcher: Arc<Dispatcher>,
    timings: LinkTimings,
    ssh: SshOptions,
    links: Mutex<HashMap<String, Entry>>,
}

fn host_status(status: &LinkStatus) -> HostStatus {
    match status {
        LinkStatus::Connecting => HostStatus::Connecting,
        LinkStatus::Connected { .. } => HostStatus::Connected,
        LinkStatus::Disconnected { .. } => HostStatus::Disconnected,
    }
}

fn daemon_version(status: &LinkStatus) -> Option<String> {
    match status {
        LinkStatus::Connected { runner_version } => Some(runner_version.clone()),
        _ => None,
    }
}

impl HostLinks {
    pub fn new(dispatcher: Arc<Dispatcher>, timings: LinkTimings, ssh: SshOptions) -> Self {
        Self {
            dispatcher,
            timings,
            ssh,
            links: Mutex::new(HashMap::new()),
        }
    }

    /// Starts supervising a host reached over ssh.
    pub fn add(&self, name: &str, ssh_target: &str) -> Result<(), HostError> {
        let connector = SshConnector::new(ssh_target, &self.ssh)?;
        self.add_with_connector(name, ssh_target, Arc::new(connector))
    }

    pub fn add_with_connector(
        &self,
        name: &str,
        ssh_target: &str,
        connector: Arc<dyn Connector>,
    ) -> Result<(), HostError> {
        let mut links = self.links.lock().unwrap();
        if links.contains_key(name) {
            return Err(HostError::Exists(name.to_string()));
        }
        let handler = Arc::new(ScopedHandler {
            dispatcher: self.dispatcher.clone(),
            scope: Scope::Host(name.to_string()),
        });
        let bus = self.dispatcher.bus().clone();
        let (host_name, target) = (name.to_string(), ssh_target.to_string());
        let on_status = Arc::new(move |status: LinkStatus| {
            bus.publish(&Event::HostChanged(Host {
                name: host_name.clone(),
                ssh_target: target.clone(),
                daemon_version: daemon_version(&status),
                status: host_status(&status),
            }));
        });
        let handle = supervise(connector, handler, self.timings.clone(), on_status);
        links.insert(
            name.to_string(),
            Entry {
                ssh_target: ssh_target.to_string(),
                handle,
            },
        );
        Ok(())
    }

    /// Stops the link. Remote tmux sessions keep running; only Core's control is dropped.
    pub fn remove(&self, name: &str) -> bool {
        self.links.lock().unwrap().remove(name).is_some()
    }

    pub fn hosts(&self) -> Vec<Host> {
        let links = self.links.lock().unwrap();
        let mut hosts: Vec<Host> = links
            .iter()
            .map(|(name, e)| {
                let status = e.handle.status();
                Host {
                    name: name.clone(),
                    ssh_target: e.ssh_target.clone(),
                    daemon_version: daemon_version(&status),
                    status: host_status(&status),
                }
            })
            .collect();
        hosts.sort_by(|a, b| a.name.cmp(&b.name));
        hosts
    }

    /// Runs a workspace operation on the host's Runner (`runner.exec`).
    pub async fn exec(
        &self,
        host: &str,
        op: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        self.call(
            host,
            "runner.exec",
            json!({"op": op, "args": args}),
            timeout,
        )
        .await
    }

    pub async fn call(
        &self,
        host: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        // Clone-free: take the peer through the handle while holding the lock only briefly.
        let fut = {
            let links = self.links.lock().unwrap();
            let entry = links.get(host).ok_or_else(|| RpcError {
                code: switchyard_proto::error_code::NOT_FOUND,
                message: format!("unknown host {host}"),
            })?;
            entry.handle.call_future(method, params, timeout)
        };
        fut.await
    }
}

/// Runs workspace ops on one host's Runner.
pub struct HostCaller {
    links: Arc<HostLinks>,
    host: String,
}

impl HostCaller {
    pub fn new(links: Arc<HostLinks>, host: &str) -> Self {
        Self {
            links,
            host: host.to_string(),
        }
    }
}

#[async_trait::async_trait]
impl switchyard_runner::ops::OpCaller for HostCaller {
    async fn exec(&self, op: &str, args: Value) -> Result<Value, RpcError> {
        self.links
            .exec(&self.host, op, args, Duration::from_secs(60))
            .await
    }
}
