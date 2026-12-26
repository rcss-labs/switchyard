//! Event fan-out. Publishing never waits: a subscriber whose queue is full is disconnected, so
//! one slow client cannot delay the others. Clients re-list after reconnecting (docs/api.md).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use switchyard_proto::Event;
use tokio::sync::{mpsc, watch};

pub type Line = Arc<str>;

struct Subscriber {
    tx: mpsc::Sender<Line>,
    kill: Arc<watch::Sender<bool>>,
    /// The process of the connection, where the kernel named it.
    pid: Option<u32>,
}

/// Stands in front of the notices: one that it keeps is not sent (the hold).
pub trait NoticeGate: Send + Sync {
    fn keeps(&self, event: &Event) -> bool;
}

#[derive(Clone, Default)]
pub struct EventBus {
    subs: Arc<Mutex<HashMap<u64, Subscriber>>>,
    gate: Arc<OnceLock<Arc<dyn NoticeGate>>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a connection's outbound queue. `kill` is signalled if the queue overflows.
    pub fn subscribe(&self, conn_id: u64, tx: mpsc::Sender<Line>, kill: Arc<watch::Sender<bool>>) {
        self.subscribe_process(conn_id, None, tx, kill);
    }

    /// `subscribe` for the connection of the process `pid`.
    pub fn subscribe_process(
        &self,
        conn_id: u64,
        pid: Option<u32>,
        tx: mpsc::Sender<Line>,
        kill: Arc<watch::Sender<bool>>,
    ) {
        self.subs
            .lock()
            .unwrap()
            .insert(conn_id, Subscriber { tx, kill, pid });
    }

    /// Whether the process `pid` has a connection that is subscribed.
    pub fn has_subscriber_of(&self, pid: u32) -> bool {
        let subs = self.subs.lock().unwrap();
        subs.values().any(|sub| sub.pid == Some(pid))
    }

    pub fn unsubscribe(&self, conn_id: u64) {
        self.subs.lock().unwrap().remove(&conn_id);
    }

    pub fn subscriber_count(&self) -> usize {
        self.subs.lock().unwrap().len()
    }

    fn encode(event: &Event) -> Line {
        let params = serde_json::to_value(event).unwrap_or(serde_json::Value::Null);
        serde_json::json!({"jsonrpc": "2.0", "method": "event", "params": params})
            .to_string()
            .into()
    }

    /// Sends an event to one subscriber. False when that connection has not subscribed or cannot
    /// take it now.
    pub fn publish_to(&self, conn_id: u64, event: &Event) -> bool {
        let subs = self.subs.lock().unwrap();
        subs.get(&conn_id)
            .is_some_and(|sub| sub.tx.try_send(Self::encode(event)).is_ok())
    }

    /// Sets the gate of every clone of this bus; only the first call does.
    pub fn set_gate(&self, gate: Arc<dyn NoticeGate>) {
        let _ = self.gate.set(gate);
    }

    pub fn publish(&self, event: &Event) {
        // Asked without a lock of this bus: the gate may take its own.
        if matches!(event, Event::Notice { .. })
            && self.gate.get().is_some_and(|gate| gate.keeps(event))
        {
            return;
        }
        self.publish_past_gate(event);
    }

    /// Sends to every subscriber, also what the gate would keep. False when nobody got it.
    pub fn publish_past_gate(&self, event: &Event) -> bool {
        let line = Self::encode(event);
        let mut sent = false;
        self.subs
            .lock()
            .unwrap()
            .retain(|id, sub| match sub.tx.try_send(line.clone()) {
                Ok(()) => {
                    sent = true;
                    true
                }
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!(conn = id, "dropping slow event subscriber");
                    sub.kill.send_replace(true);
                    false
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            });
        sent
    }
}
