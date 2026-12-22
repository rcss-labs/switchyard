//! A bidirectional JSON-RPC 2.0 peer over any byte stream, one JSON object per line.
//!
//! Both ends can send requests and answer them, which lets a single SSH channel carry
//! Core -> Runner operations and Runner -> Core hook and credential calls.

use crate::wire::{self, Line, MAX_LINE_BYTES};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, method, RpcError};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::sync::{mpsc, oneshot, watch, Semaphore};
use tokio::task::AbortHandle;

pub const INVALID_REQUEST: i64 = -32600;
const MAX_IN_FLIGHT: usize = 32;
const OUTBOUND_QUEUE: usize = 256;
/// Calls that wait for the owner, counted apart so that they never hold up the others.
const MAX_WAITING: usize = 1024;
/// Notification `{"id": <request>}`: nobody waits for that answer any more.
const CANCEL: &str = "rpc.cancel";

/// Is this a call that waits for the owner? It ends when its caller goes away, or an answer could
/// be used up for nobody.
pub fn waits_for_owner(name: &str) -> bool {
    name == method::HOOK_PERMISSION
}

#[async_trait]
pub trait Handler: Send + Sync + 'static {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError>;
}

/// A handler that refuses everything; for peers that only make calls.
pub struct NoIncoming;

#[async_trait]
impl Handler for NoIncoming {
    async fn handle(&self, method: &str, _params: Value) -> Result<Value, RpcError> {
        Err(rpc_error(
            error_code::METHOD_NOT_FOUND,
            format!("unknown method {method}"),
        ))
    }
}

pub fn rpc_error(code: i64, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
    }
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// The calls being served here that wait for the owner.
struct Waiting {
    permits: Arc<Semaphore>,
    open: Mutex<HashMap<u64, AbortHandle>>,
}

impl Waiting {
    fn end(&self, id: u64) {
        if let Some(task) = self.open.lock().unwrap().remove(&id) {
            task.abort();
        }
    }

    fn end_all(&self) {
        for (_, task) in self.open.lock().unwrap().drain() {
            task.abort();
        }
    }
}

/// A call without its answer. When the caller stops waiting, the other side is told.
struct Unanswered<'a> {
    inner: &'a Inner,
    id: u64,
    waits: bool,
}

impl Drop for Unanswered<'_> {
    fn drop(&mut self) {
        let open = self.inner.pending.lock().unwrap().remove(&self.id);
        if open.is_some() && self.waits {
            let line = json!({"jsonrpc": "2.0", "method": CANCEL, "params": {"id": self.id}});
            let _ = self.inner.out.try_send(wire::encode(&line));
        }
    }
}

struct Inner {
    out: mpsc::Sender<String>,
    pending: Pending,
    waiting: Arc<Waiting>,
    next_id: AtomicU64,
    closed: watch::Receiver<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    _guard: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        self.waiting.end_all();
    }
}

#[derive(Clone)]
pub struct Peer {
    inner: Arc<Inner>,
}

/// A peer that does not keep the connection alive.
#[derive(Clone)]
pub struct WeakPeer(std::sync::Weak<Inner>);

impl WeakPeer {
    pub fn upgrade(&self) -> Option<Peer> {
        self.0.upgrade().map(|inner| Peer { inner })
    }
}

impl Peer {
    /// Starts reader and writer tasks. `guard` is kept alive for the life of the peer
    /// (for example a child process that is killed on drop).
    pub fn start<R, W>(
        reader: R,
        writer: W,
        handler: Arc<dyn Handler>,
        guard: Option<Box<dyn std::any::Any + Send + Sync>>,
    ) -> Peer
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        Self::start_cyclic(reader, writer, move |_| handler, guard)
    }

    /// Like [`Peer::start`], for a handler that needs to reach its own peer (to call back, or to
    /// register itself). The handler gets a [`WeakPeer`], which does not keep the peer alive, so
    /// no reference cycle is made. Nothing is read from the stream before the peer exists.
    pub fn start_cyclic<R, W>(
        reader: R,
        writer: W,
        make_handler: impl FnOnce(WeakPeer) -> Arc<dyn Handler>,
        guard: Option<Box<dyn std::any::Any + Send + Sync>>,
    ) -> Peer
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (ready_tx, ready_rx) = oneshot::channel::<()>();
        let inner = Arc::new_cyclic(|weak| {
            let handler = make_handler(WeakPeer(weak.clone()));
            Self::build(reader, writer, handler, guard, ready_rx)
        });
        let _ = ready_tx.send(());
        Peer { inner }
    }

    fn build<R, W>(
        reader: R,
        writer: W,
        handler: Arc<dyn Handler>,
        guard: Option<Box<dyn std::any::Any + Send + Sync>>,
        ready: oneshot::Receiver<()>,
    ) -> Inner
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (out_tx, mut out_rx) = mpsc::channel::<String>(OUTBOUND_QUEUE);
        let (closed_tx, closed_rx) = watch::channel(false);
        let closed_tx = Arc::new(closed_tx);
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));

        let waiting = Arc::new(Waiting {
            permits: Arc::new(Semaphore::new(MAX_WAITING)),
            open: Mutex::default(),
        });

        let writer_closed = closed_tx.clone();
        let writer_task = tokio::spawn(async move {
            let mut writer = writer;
            while let Some(line) = out_rx.recv().await {
                if wire::write_line(&mut writer, &line).await.is_err() {
                    break;
                }
            }
            let _ = writer_closed.send(true);
        });

        let reader_pending = pending.clone();
        let reader_out = out_tx.clone();
        let reader_waiting = waiting.clone();
        let reader_task = tokio::spawn(async move {
            // Wait until the peer exists: a handler may look it up through its `WeakPeer`.
            let _ = ready.await;
            let mut reader = BufReader::new(reader);
            let permits = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
            loop {
                match wire::read_line_limited(&mut reader, MAX_LINE_BYTES).await {
                    Ok(Line::Data(bytes)) => {
                        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                            let _ = reader_out
                                .send(error_line(None, error_code::PARSE, "parse error"))
                                .await;
                            continue;
                        };
                        route(
                            value,
                            &reader_pending,
                            &reader_out,
                            &handler,
                            &permits,
                            &reader_waiting,
                        )
                        .await;
                    }
                    Ok(Line::TooLong) => {
                        let _ = reader_out
                            .send(error_line(None, error_code::PARSE, "line too long"))
                            .await;
                        break;
                    }
                    Ok(Line::Eof) | Err(_) => break,
                }
            }
            fail_all(&reader_pending, "link closed");
            reader_waiting.end_all();
            let _ = closed_tx.send(true);
        });

        Inner {
            out: out_tx,
            pending,
            waiting,
            next_id: AtomicU64::new(1),
            closed: closed_rx,
            tasks: vec![writer_task, reader_task],
            _guard: guard,
        }
    }

    pub fn downgrade(&self) -> WeakPeer {
        WeakPeer(Arc::downgrade(&self.inner))
    }

    /// Sends a notification (no `id`, no answer). Fails when the stream is closed or its queue
    /// is full; a notification is never waited for.
    pub fn notify(&self, method: &str, params: Value) -> bool {
        if self.is_closed() {
            return false;
        }
        let line = wire::encode(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
        self.inner.out.try_send(line).is_ok()
    }

    /// A handle on "has the stream ended" that does not keep the connection alive. It reports an
    /// error from `changed()` once the peer is dropped, which also means it ended.
    pub fn closed_watch(&self) -> watch::Receiver<bool> {
        self.inner.closed.clone()
    }

    pub fn is_closed(&self) -> bool {
        *self.inner.closed.borrow()
    }

    /// Resolves when the stream has ended.
    pub async fn closed(&self) {
        let mut rx = self.inner.closed.clone();
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        if self.is_closed() {
            return Err(rpc_error(error_code::INTERNAL, "link closed"));
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().unwrap().insert(id, tx);
        let _unanswered = Unanswered {
            inner: &self.inner,
            id,
            waits: waits_for_owner(method),
        };
        let line =
            wire::encode(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        if self.inner.out.send(line).await.is_err() {
            return Err(rpc_error(error_code::INTERNAL, "link closed"));
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(rpc_error(error_code::INTERNAL, "link closed")),
            Err(_) => Err(rpc_error(error_code::INTERNAL, "call timed out")),
        }
    }
}

fn fail_all(pending: &Pending, why: &str) {
    let drained: Vec<_> = pending.lock().unwrap().drain().collect();
    for (_, tx) in drained {
        let _ = tx.send(Err(rpc_error(error_code::INTERNAL, why)));
    }
}

fn error_line(id: Option<u64>, code: i64, message: &str) -> String {
    wire::encode(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    }))
}

async fn route(
    value: Value,
    pending: &Pending,
    out: &mpsc::Sender<String>,
    handler: &Arc<dyn Handler>,
    permits: &Arc<Semaphore>,
    waiting: &Arc<Waiting>,
) {
    if value.get("method").is_some() {
        let id = value.get("id").and_then(Value::as_u64);
        let method = value.get("method").and_then(Value::as_str);
        let (Some(id), Some(method)) = (id, method) else {
            if let (None, Some(CANCEL)) = (value.get("id"), method) {
                if let Some(id) = value["params"]["id"].as_u64() {
                    waiting.end(id);
                }
                return;
            }
            // Other notifications and malformed ids are ignored; only requests with u64 ids are
            // served.
            if value.get("id").is_some() {
                let _ = out
                    .send(error_line(None, INVALID_REQUEST, "invalid request"))
                    .await;
            }
            return;
        };
        let method = method.to_owned();
        let params = value.get("params").cloned().unwrap_or(Value::Null);
        let waits = waits_for_owner(&method);
        let permit = if waits {
            let taken = waiting.open.lock().unwrap().contains_key(&id);
            let free = waiting.permits.clone().try_acquire_owned().ok();
            let Some(permit) = free.filter(|_| !taken) else {
                let line = error_line(Some(id), error_code::INTERNAL, "too many approvals are waiting on this computer. Answer some of them in Switchyard, then let the agent make this call again");
                let _ = out.send(line).await;
                return;
            };
            permit
        } else {
            let Ok(permit) = permits.clone().acquire_owned().await else {
                return;
            };
            permit
        };
        let handler = handler.clone();
        let out = out.clone();
        let mine = waits.then(|| waiting.clone());
        let serve = async move {
            let line = match handler.handle(&method, params).await {
                Ok(result) => wire::encode(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
                Err(e) => error_line(Some(id), e.code, &e.message),
            };
            if let Some(waiting) = mine {
                waiting.open.lock().unwrap().remove(&id);
            }
            let _ = out.send(line).await;
            drop(permit);
        };
        if waits {
            // Held over the start, so that a quick answer does not look for its entry too early.
            let mut open = waiting.open.lock().unwrap();
            open.insert(id, tokio::spawn(serve).abort_handle());
        } else {
            tokio::spawn(serve);
        }
    } else if let Some(id) = value.get("id").and_then(Value::as_u64) {
        let outcome = if let Some(err) = value.get("error") {
            Err(serde_json::from_value::<RpcError>(err.clone())
                .unwrap_or_else(|_| rpc_error(error_code::INTERNAL, "malformed error")))
        } else {
            Ok(value.get("result").cloned().unwrap_or(Value::Null))
        };
        if let Some(tx) = pending.lock().unwrap().remove(&id) {
            let _ = tx.send(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    struct Echo;
    #[async_trait]
    impl Handler for Echo {
        async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
            match method {
                "echo" => Ok(params),
                "slow" => {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Ok(Value::Null)
                }
                _ => Err(rpc_error(error_code::METHOD_NOT_FOUND, "nope")),
            }
        }
    }

    fn pair() -> (Peer, Peer) {
        let (a, b) = duplex(1 << 16);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        (
            Peer::start(ar, aw, Arc::new(Echo), None),
            Peer::start(br, bw, Arc::new(Echo), None),
        )
    }

    #[tokio::test]
    async fn both_sides_can_call_each_other() {
        let (a, b) = pair();
        let t = Duration::from_secs(2);
        assert_eq!(
            a.call("echo", json!({"x": 1}), t).await.unwrap(),
            json!({"x": 1})
        );
        assert_eq!(b.call("echo", json!([2]), t).await.unwrap(), json!([2]));
        let err = a.call("zzz", Value::Null, t).await.unwrap_err();
        assert_eq!(err.code, error_code::METHOD_NOT_FOUND);
    }

    #[tokio::test]
    async fn pending_calls_fail_when_the_other_side_goes_away() {
        let (a, b) = pair();
        let call = tokio::spawn({
            let a = a.clone();
            async move { a.call("slow", Value::Null, Duration::from_secs(20)).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(b);
        let err = call.await.unwrap().unwrap_err();
        assert_eq!(err.code, error_code::INTERNAL);
        tokio::time::timeout(Duration::from_secs(2), a.closed())
            .await
            .unwrap();
        assert!(a.is_closed());
    }

    #[tokio::test]
    async fn calls_time_out() {
        let (a, _b) = pair();
        let err = a
            .call("slow", Value::Null, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.message.contains("timed out"));
    }

    /// Answers `hook.permission` never, and knows how many of them still wait.
    #[derive(Default)]
    struct Owner(Arc<AtomicU64>);

    struct Waiting(Arc<AtomicU64>);
    impl Drop for Waiting {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl Handler for Owner {
        async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
            if method == "hook.permission" {
                self.0.fetch_add(1, Ordering::SeqCst);
                let _waiting = Waiting(self.0.clone());
                std::future::pending::<()>().await;
            }
            Ok(params)
        }
    }

    async fn count_is(count: &AtomicU64, want: u64) {
        for _ in 0..200 {
            if count.load(Ordering::SeqCst) == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{} wait, not {want}", count.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_question_nobody_waits_for_any_more_is_taken_back() {
        let (a, b) = duplex(1 << 16);
        let count = Arc::new(AtomicU64::new(0));
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let hook = Peer::start(ar, aw, Arc::new(NoIncoming), None);
        let _owner = Peer::start(br, bw, Arc::new(Owner(count.clone())), None);
        let ask = |limit: Duration| {
            let hook = hook.clone();
            tokio::spawn(async move { hook.call("hook.permission", Value::Null, limit).await })
        };
        let long = Duration::from_secs(60);
        // More than the ordinary calls that may run at once, and those still go through.
        let asked: Vec<_> = (0..40).map(|_| ask(long)).collect();
        count_is(&count, 40).await;
        let t = Duration::from_secs(2);
        assert_eq!(hook.call("echo", json!(1), t).await.unwrap(), json!(1));

        asked[0].abort();
        count_is(&count, 39).await;
        let late = ask(Duration::from_millis(100)).await.unwrap();
        assert!(late.is_err());
        count_is(&count, 39).await;

        drop(asked);
        drop(hook);
    }

    #[tokio::test]
    async fn questions_end_with_the_connection_they_came_on() {
        let (a, b) = duplex(1 << 16);
        let count = Arc::new(AtomicU64::new(0));
        let (br, bw) = tokio::io::split(b);
        let _owner = Peer::start(br, bw, Arc::new(Owner(count.clone())), None);
        let mut hook = a;
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": "hook.permission", "params": {}});
        wire::write_line(&mut hook, &wire::encode(&line))
            .await
            .unwrap();
        count_is(&count, 1).await;
        drop(hook);
        count_is(&count, 0).await;
    }
}
