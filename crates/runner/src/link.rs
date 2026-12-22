//! Core-side supervisor for one host: connect, handshake, keep alive, reconnect with backoff.

use crate::peer::{Handler, Peer};
use crate::ssh::Connector;
use crate::{linkkey, LINK_PROTOCOL};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_proto::RpcError;
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus {
    Connecting,
    Connected {
        runner_version: String,
    },
    /// The Runner on the host speaks an older link protocol: it can still start agents in tmux,
    /// which Core no longer does. Nothing is sent to it until it is updated.
    NeedsUpdate {
        runner_version: String,
    },
    Disconnected {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct LinkTimings {
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    pub handshake_timeout: Duration,
    pub ping_interval: Duration,
    pub ping_timeout: Duration,
}

impl Default for LinkTimings {
    fn default() -> Self {
        Self {
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            handshake_timeout: Duration::from_secs(15),
            ping_interval: Duration::from_secs(15),
            ping_timeout: Duration::from_secs(10),
        }
    }
}

pub type StatusCallback = Arc<dyn Fn(LinkStatus) + Send + Sync>;

pub struct LinkHandle {
    peer: watch::Receiver<Option<Peer>>,
    status: watch::Receiver<LinkStatus>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for LinkHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl LinkHandle {
    pub fn status(&self) -> LinkStatus {
        self.status.borrow().clone()
    }

    /// Calls a method on the Runner. Fails at once while the host is disconnected.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        self.call_future(method, params, timeout).await
    }

    /// Like [`LinkHandle::call`] but returns an owned future, so callers can release locks first.
    pub fn call_future(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, RpcError>> + Send + 'static {
        let peer = self.peer.borrow().clone();
        let method = method.to_string();
        async move {
            match peer {
                Some(p) => p.call(&method, params, timeout).await,
                None => Err(crate::peer::rpc_error(
                    switchyard_proto::error_code::INTERNAL,
                    "host disconnected",
                )),
            }
        }
    }

    /// Waits until the status satisfies `pred` or the timeout passes.
    pub async fn wait_for(
        &mut self,
        timeout: Duration,
        pred: impl Fn(&LinkStatus) -> bool,
    ) -> bool {
        tokio::time::timeout(timeout, async {
            loop {
                if pred(&self.status.borrow_and_update()) {
                    return true;
                }
                if self.status.changed().await.is_err() {
                    return false;
                }
            }
        })
        .await
        .unwrap_or(false)
    }
}

/// The identity this process gives every host it connects to. Random per process: a Core that
/// wants its runs to survive its own restart passes a stored one to [`supervise_as`].
pub fn process_core_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        linkkey::generate().unwrap_or_else(|_| format!("core-{}-{:x}", std::process::id(), nanos()))
    })
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Starts the supervisor. `handler` serves calls the Runner makes to Core over this link and
/// must apply the host's scope itself.
pub fn supervise(
    connector: Arc<dyn Connector>,
    handler: Arc<dyn Handler>,
    timings: LinkTimings,
    on_status: StatusCallback,
) -> LinkHandle {
    supervise_as(
        process_core_id().to_owned(),
        connector,
        handler,
        timings,
        on_status,
    )
}

/// Who Core says it is to a host, and the link protocol it wants to speak.
#[derive(Debug, Clone)]
pub struct CoreIdentity {
    pub core_id: String,
    pub protocol: u32,
}

impl From<String> for CoreIdentity {
    fn from(core_id: String) -> Self {
        Self {
            core_id,
            protocol: LINK_PROTOCOL,
        }
    }
}

/// Like [`supervise`], as the Core named `core_id` (16 to 128 letters, digits, `-`, `_`). A host
/// lets only one Core at a time hold its link, and gives runs and launches only to the Core that
/// made them: the same `core_id` after a reconnect or a restart is that Core again.
pub fn supervise_as(
    core_id: String,
    connector: Arc<dyn Connector>,
    handler: Arc<dyn Handler>,
    timings: LinkTimings,
    on_status: StatusCallback,
) -> LinkHandle {
    supervise_with(core_id.into(), connector, handler, timings, on_status)
}

/// Like [`supervise_as`], with the link protocol to ask for.
pub fn supervise_with(
    core: CoreIdentity,
    connector: Arc<dyn Connector>,
    handler: Arc<dyn Handler>,
    timings: LinkTimings,
    on_status: StatusCallback,
) -> LinkHandle {
    let (peer_tx, peer_rx) = watch::channel(None);
    let (status_tx, status_rx) = watch::channel(LinkStatus::Disconnected {
        reason: "not started".into(),
    });
    let set_status = move |s: LinkStatus| {
        status_tx.send_replace(s.clone());
        on_status(s);
    };
    let task = tokio::spawn(async move {
        let mut backoff = timings.backoff_initial;
        loop {
            set_status(LinkStatus::Connecting);
            let started = Instant::now();
            let reason = match run_once(
                &*connector,
                &handler,
                &timings,
                &core,
                &peer_tx,
                &set_status,
            )
            .await
            {
                Ok(()) => "link closed".to_string(),
                Err(e) => e,
            };
            peer_tx.send_replace(None);
            set_status(LinkStatus::Disconnected { reason });
            if started.elapsed() > Duration::from_secs(30) {
                backoff = timings.backoff_initial;
            }
            let jitter = Duration::from_millis(
                u64::from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_millis())
                        .unwrap_or(0)
                        % 100,
                ) * backoff.as_millis().min(1000) as u64
                    / 1000,
            );
            tokio::time::sleep(backoff + jitter).await;
            backoff = (backoff * 2).min(timings.backoff_max);
        }
    });
    LinkHandle {
        peer: peer_rx,
        status: status_rx,
        task,
    }
}

async fn run_once(
    connector: &dyn Connector,
    handler: &Arc<dyn Handler>,
    timings: &LinkTimings,
    core: &CoreIdentity,
    peer_tx: &watch::Sender<Option<Peer>>,
    set_status: &impl Fn(LinkStatus),
) -> Result<(), String> {
    let transport = tokio::time::timeout(timings.handshake_timeout, connector.connect())
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect failed: {e}"))?;
    let peer = Peer::start(
        transport.reader,
        transport.writer,
        handler.clone(),
        transport.guard,
    );
    let hello = peer
        .call(
            "runner.hello",
            json!({"protocol": core.protocol, "core_id": core.core_id}),
            timings.handshake_timeout,
        )
        .await
        .map_err(|e| format!("handshake failed: {}", e.message))?;
    let runner_version = hello
        .get("runner_version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    match hello.get("protocol").and_then(Value::as_u64) {
        Some(p) if p == u64::from(core.protocol) => {
            peer_tx.send_replace(Some(peer.clone()));
            set_status(LinkStatus::Connected { runner_version });
        }
        Some(p) if p < u64::from(core.protocol) => {
            // Kept open and watched, but not offered to callers.
            set_status(LinkStatus::NeedsUpdate { runner_version });
        }
        _ => return Err("runner speaks a different link protocol".into()),
    }

    // Application-level keepalive: half-open TCP behind ssh can take minutes to notice.
    let mut ticker = tokio::time::interval(timings.ping_interval);
    ticker.tick().await;
    loop {
        tokio::select! {
            _ = peer.closed() => return Ok(()),
            _ = ticker.tick() => {
                if peer.call("runner.ping", Value::Null, timings.ping_timeout).await.is_err() {
                    return Err("keepalive failed".into());
                }
            }
        }
    }
}
