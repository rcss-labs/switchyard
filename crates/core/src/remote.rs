//! Remote hosts: one supervised Runner link per host, with that host's scope applied to
//! everything the Runner sends back. See `docs/remote.md`.

use crate::api::Scope;
use crate::dispatch::{Dispatcher, ScopedHandler};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{Event, Host, HostStatus, RpcError};
use switchyard_runner::link::{process_core_id, supervise_as, LinkHandle, LinkStatus, LinkTimings};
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
    /// Where each host's link key lives (`<name>.key`).
    key_dir: Option<std::path::PathBuf>,
    links: Mutex<HashMap<String, Entry>>,
    /// The program paths of each host as they are stored, for the host records that are sent out.
    programs: Arc<Mutex<HashMap<String, [String; 3]>>>,
    core_id: String,
}

/// The name by which hosts know this Core again after a restart: they stop the runs of a Core
/// that does not come back. It belongs to the data folder: a Core that was started on a copy of
/// it is another one, and gets a name of its own.
pub fn stored_core_id(data_dir: &std::path::Path) -> String {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = data_dir.join("core-id.json");
    let folder = crate::paths::real(data_dir).display().to_string();
    let stored = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["folder"] == folder.as_str())
        .and_then(|v| v["id"].as_str().map(str::to_string))
        .filter(|id| switchyard_proto::linkkey::is_valid_key(id));
    if let Some(id) = stored {
        return id;
    }
    let id = process_core_id().to_string();
    let write = || -> std::io::Result<()> {
        let _ = std::fs::remove_file(&path);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(json!({"id": id, "folder": folder}).to_string().as_bytes())
    };
    if let Err(e) = write() {
        tracing::warn!("hosts will not know this Core again after a restart: {e}");
    }
    id
}

fn host_record(
    name: &str,
    ssh_target: &str,
    status: &LinkStatus,
    programs: &Mutex<HashMap<String, [String; 3]>>,
) -> Host {
    let stored = programs.lock().unwrap().get(name).cloned();
    let [claude_path, codex_path, opencode_path] = stored.unwrap_or_default();
    let status_now = host_status(status);
    Host {
        name: name.to_string(),
        ssh_target: ssh_target.to_string(),
        daemon_version: daemon_version(status),
        status: status_now,
        update_command: (status_now == HostStatus::NeedsUpdate)
            .then(|| Host::update_command_for(name, ssh_target)),
        claude_path: Some(claude_path),
        codex_path: Some(codex_path),
        opencode_path: Some(opencode_path).filter(|p| !p.is_empty()),
    }
}

fn host_status(status: &LinkStatus) -> HostStatus {
    match status {
        LinkStatus::Connecting => HostStatus::Connecting,
        LinkStatus::Connected { .. } => HostStatus::Connected,
        LinkStatus::Disconnected { .. } => HostStatus::Disconnected,
        LinkStatus::NeedsUpdate { .. } => HostStatus::NeedsUpdate,
    }
}

fn daemon_version(status: &LinkStatus) -> Option<String> {
    match status {
        LinkStatus::Connected { runner_version, .. }
        | LinkStatus::NeedsUpdate { runner_version } => Some(runner_version.clone()),
        _ => None,
    }
}

impl HostLinks {
    pub fn new(dispatcher: Arc<Dispatcher>, timings: LinkTimings, ssh: SshOptions) -> Self {
        Self {
            dispatcher,
            timings,
            ssh,
            key_dir: None,
            links: Mutex::new(HashMap::new()),
            programs: Arc::default(),
            core_id: process_core_id().to_string(),
        }
    }

    pub fn with_core_id(mut self, core_id: String) -> Self {
        self.core_id = core_id;
        self
    }

    pub fn with_key_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.key_dir = Some(dir);
        self
    }

    pub fn key_path(&self, name: &str) -> Option<std::path::PathBuf> {
        self.key_dir.as_ref().map(|d| d.join(format!("{name}.key")))
    }

    /// Stores the key Core presents to this host's Runner (0600, in a private directory).
    pub fn store_key(&self, name: &str, key: &str) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let (Some(dir), Some(path)) = (self.key_dir.as_ref(), self.key_path(name)) else {
            return Err(std::io::Error::other("no directory for link keys"));
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(key.as_bytes())
    }

    pub fn forget_key(&self, name: &str) {
        if let Some(path) = self.key_path(name) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Starts supervising a host reached over ssh.
    pub fn add(&self, name: &str, ssh_target: &str) -> Result<(), HostError> {
        let path = self.key_path(name);
        let connector = SshConnector::new(ssh_target, &self.ssh)?.with_key(Arc::new(move || {
            let text = std::fs::read_to_string(path.as_ref()?).ok()?;
            let key = text.trim().to_string();
            switchyard_proto::linkkey::is_valid_key(&key).then_some(key)
        }));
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
        let programs = self.programs.clone();
        let dispatcher = self.dispatcher.clone();
        let on_status = Arc::new(move |status: LinkStatus| {
            dispatcher.api().host_changed(&host_name);
            bus.publish(&Event::HostChanged(host_record(
                &host_name, &target, &status, &programs,
            )));
        });
        let handle = supervise_as(
            self.core_id.clone(),
            connector,
            handler,
            self.timings.clone(),
            on_status,
        );
        links.insert(
            name.to_string(),
            Entry {
                ssh_target: ssh_target.to_string(),
                handle,
            },
        );
        Ok(())
    }

    /// The program paths that go out with this host's record from now on.
    pub fn set_programs(&self, host: &Host) {
        let paths = [&host.claude_path, &host.codex_path, &host.opencode_path];
        let paths = paths.map(|p| p.clone().unwrap_or_default());
        let mut programs = self.programs.lock().unwrap();
        programs.insert(host.name.clone(), paths);
    }

    /// Stops the link; only Core's control is dropped.
    pub fn remove(&self, name: &str) -> bool {
        self.forget_key(name);
        self.programs.lock().unwrap().remove(name);
        self.links.lock().unwrap().remove(name).is_some()
    }

    pub fn hosts(&self) -> Vec<Host> {
        let links = self.links.lock().unwrap();
        let mut hosts: Vec<Host> = links
            .iter()
            .map(|(name, e)| host_record(name, &e.ssh_target, &e.handle.status(), &self.programs))
            .collect();
        hosts.sort_by(|a, b| a.name.cmp(&b.name));
        hosts
    }

    /// Whether agents of an earlier version may still work on the host, and why. `None` while it
    /// is not connected: then nobody knows.
    pub fn old_agents(&self, host: &str) -> Option<Option<String>> {
        match self.links.lock().unwrap().get(host)?.handle.status() {
            LinkStatus::Connected { old_agents, .. } => Some(old_agents),
            _ => None,
        }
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
                data: None,
            })?;
            if matches!(entry.handle.status(), LinkStatus::NeedsUpdate { .. }) {
                return Err(RpcError {
                    code: switchyard_proto::error_code::CONFLICT,
                    message: format!(
                        "Update Switchyard on {host}: the version there is too old. Run this on this computer: {}",
                        Host::update_command_for(host, &entry.ssh_target)
                    ), data: None });
            }
            entry.handle.call_future(method, params, timeout)
        };
        fut.await
    }
}

/// Runs workspace ops on one host's Runner.
pub struct HostCaller {
    links: Arc<HostLinks>,
    host: String,
    /// For what takes as long as a copy is big.
    remove_limit: Duration,
}

/// How long one operation of a host is waited for.
fn op_limit(op: &str, args: &Value, remove_limit: Duration) -> Duration {
    let millis = args.get("limit_millis").and_then(Value::as_u64);
    match op {
        // The Runner gives a push ten minutes, as Core does on its own computer.
        "push_branch" => Duration::from_secs(610),
        "remove_copy" | "copy_there" => remove_limit,
        // Longer than the Runner measures, so that a size that took all its time still arrives.
        "copy_size" => Duration::from_millis(millis.unwrap_or(0)) + Duration::from_secs(60),
        "restore_copy" => Duration::from_secs(610),
        // Many tools, five seconds each, four at a time.
        "ask" => Duration::from_secs(180),
        // Longer than the Runner gives a check, shorter than the apps wait for a try.
        "server_check" => Duration::from_secs(65),
        // Longer than git is given.
        "fetch" => Duration::from_secs(180),
        _ => Duration::from_secs(60),
    }
}

impl HostCaller {
    pub fn new(links: Arc<HostLinks>, host: &str) -> Self {
        Self {
            links,
            host: host.to_string(),
            remove_limit: Duration::from_secs(60),
        }
    }

    pub fn with_remove_limit(mut self, limit: Duration) -> Self {
        self.remove_limit = limit;
        self
    }
}

#[async_trait::async_trait]
impl switchyard_runner::ops::OpCaller for HostCaller {
    async fn exec(&self, op: &str, args: Value) -> Result<Value, RpcError> {
        let limit = op_limit(op, &args, self.remove_limit);
        self.links.exec(&self.host, op, args, limit).await
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    #[test]
    fn a_check_is_waited_for_longer_than_it_runs() {
        // 52 seconds, and what the Runner waits until the program is gone; the Mac app waits
        // 75 seconds for the whole try.
        let waited = op_limit("server_check", &json!({}), Duration::from_secs(1));
        assert!(waited > Duration::from_secs(60), "{waited:?}");
        assert!(waited < Duration::from_secs(75), "{waited:?}");
    }

    #[test]
    fn a_size_is_waited_for_longer_than_it_is_measured() {
        for millis in [60_000u64, 600_000] {
            let args = json!({"path": "/x", "limit_millis": millis});
            let waited = op_limit("copy_size", &args, Duration::from_secs(1));
            assert!(
                waited >= Duration::from_millis(millis) + Duration::from_secs(30),
                "{waited:?}"
            );
        }
    }
}
