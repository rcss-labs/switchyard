//! A bidirectional JSON-RPC 2.0 peer over any byte stream, one JSON object per line.
//!
//! Both ends can send requests and answer them, which lets a single SSH channel carry
//! Core -> Runner operations and Runner -> Core hook and credential calls.

use crate::caller;
use crate::wire::{self, Line, MAX_LINE_BYTES};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::sync::{mpsc, oneshot, watch, Semaphore};

pub const INVALID_REQUEST: i64 = -32600;
const MAX_IN_FLIGHT: usize = 32;
/// Calls that are answered when the owner does something: they wait apart, so that they never
/// hold up the reading of the stream.
/// `servers.secret` is held too: a host's Core must learn that the password helper gave up.
const HELD_METHODS: &[&str] = &["hook.answer", "servers.secret"];
const MAX_HELD: usize = 256;
/// The notification that a held call is not waited for any more.
const CANCEL: &str = "cancel";
const OUTBOUND_QUEUE: usize = 256;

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
        data: None,
    }
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// The held calls being served, by id: dropping one tells it that its caller is gone.
type Callers = Arc<Mutex<HashMap<u64, watch::Sender<()>>>>;

/// A call without its answer; when the caller stops waiting, the answer is dropped, and the other
/// side is told to stop holding it.
struct Unanswered<'a> {
    pending: &'a Pending,
    id: u64,
    held: Option<&'a mpsc::Sender<String>>,
}

impl Drop for Unanswered<'_> {
    fn drop(&mut self) {
        let unanswered = self.pending.lock().unwrap().remove(&self.id).is_some();
        let Some(out) = self.held.filter(|_| unanswered) else {
            return;
        };
        let cancel =
            wire::encode(&json!({"jsonrpc": "2.0", "method": CANCEL, "params": {"id": self.id}}));
        if let Err(mpsc::error::TrySendError::Full(cancel)) = out.try_send(cancel) {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let out = out.clone();
                runtime.spawn(async move { out.send(cancel).await });
            }
        }
    }
}

struct Inner {
    out: mpsc::Sender<String>,
    pending: Pending,
    next_id: AtomicU64,
    closed: watch::Receiver<bool>,
    callers: Callers,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    _guard: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.callers.lock().unwrap().clear();
        for task in &self.tasks {
            task.abort();
        }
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

        let callers = Callers::default();
        let reader_callers = callers.clone();
        let reader_pending = pending.clone();
        let reader_out = out_tx.clone();
        let reader_task = tokio::spawn(async move {
            // Wait until the peer exists: a handler may look it up through its `WeakPeer`.
            let _ = ready.await;
            let mut reader = BufReader::new(reader);
            let permits = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
            let held = Arc::new(Semaphore::new(MAX_HELD));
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
                            &held,
                            &reader_callers,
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
            reader_callers.lock().unwrap().clear();
            fail_all(&reader_pending, "link closed");
            let _ = closed_tx.send(true);
        });

        Inner {
            out: out_tx,
            pending,
            next_id: AtomicU64::new(1),
            closed: closed_rx,
            callers,
            tasks: vec![writer_task, reader_task],
            _guard: guard,
        }
    }

    pub fn downgrade(&self) -> WeakPeer {
        WeakPeer(Arc::downgrade(&self.inner))
    }

    /// Tells every held call of the other side that nobody waits for it, for a link that is
    /// given up although its stream has not ended.
    pub fn give_up_held(&self) {
        self.inner.callers.lock().unwrap().clear();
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
            pending: &self.inner.pending,
            id,
            held: HELD_METHODS.contains(&method).then_some(&self.inner.out),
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
    held: &Arc<Semaphore>,
    callers: &Callers,
) {
    if value.get("method").is_some() {
        let id = value.get("id").and_then(Value::as_u64);
        let method = value.get("method").and_then(Value::as_str);
        if id.is_none() && method == Some(CANCEL) {
            if let Some(id) = value.pointer("/params/id").and_then(Value::as_u64) {
                callers.lock().unwrap().remove(&id);
            }
            return;
        }
        let (Some(id), Some(method)) = (id, method) else {
            // Notifications and malformed ids are ignored; only requests with u64 ids are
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
        let is_held = HELD_METHODS.contains(&method.as_str());
        let permit = if is_held {
            let Ok(permit) = held.clone().try_acquire_owned() else {
                let busy = error_line(Some(id), error_code::INTERNAL, "too many calls wait");
                let _ = out.send(busy).await;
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
        let caller = is_held.then(|| {
            let (here, gone) = watch::channel(());
            let mut callers = callers.lock().unwrap();
            callers.retain(|_, here| !here.is_closed());
            callers.insert(id, here);
            gone
        });
        tokio::spawn(async move {
            let serve = handler.handle(&method, params);
            let answer = match caller {
                Some(gone) => caller::serve(gone, serve).await,
                None => serve.await,
            };
            let line = match answer {
                Ok(result) => wire::encode(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
                Err(e) => error_line(Some(id), e.code, &e.message),
            };
            let _ = out.send(line).await;
            drop(permit);
        });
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
                "slow" | "hook.answer" => {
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
    async fn calls_that_wait_for_the_owner_hold_nothing_else_up() {
        let (a, _b) = pair();
        for _ in 0..3 * MAX_IN_FLIGHT {
            let a = a.clone();
            tokio::spawn(async move {
                a.call("hook.answer", Value::Null, Duration::from_secs(20))
                    .await
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let echo = a.call("echo", json!(1), Duration::from_secs(5)).await;
        assert_eq!(echo.unwrap(), json!(1));
    }

    /// Says when the caller of its held call is gone.
    struct Holds(mpsc::UnboundedSender<()>);
    #[async_trait]
    impl Handler for Holds {
        async fn handle(&self, _: &str, _: Value) -> Result<Value, RpcError> {
            crate::caller::gone().await;
            let _ = self.0.send(());
            Ok(Value::Null)
        }
    }

    #[tokio::test]
    async fn a_held_call_learns_that_its_caller_gave_up_or_left() {
        let (a, b) = duplex(1 << 16);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (tx, mut gone) = mpsc::unbounded_channel();
        let caller = Peer::start(ar, aw, Arc::new(NoIncoming), None);
        let _serves = Peer::start(br, bw, Arc::new(Holds(tx)), None);
        let limit = Duration::from_secs(5);
        // It stops waiting, on a connection that stays.
        let short = Duration::from_millis(100);
        assert!(caller
            .call("hook.answer", Value::Null, short)
            .await
            .is_err());
        tokio::time::timeout(limit, gone.recv()).await.unwrap();
        // A password helper that gave up: Core must not count it as a login that got one.
        assert!(caller
            .call("servers.secret", Value::Null, short)
            .await
            .is_err());
        tokio::time::timeout(limit, gone.recv()).await.unwrap();
        // Its connection closes.
        let held = tokio::spawn({
            let caller = caller.clone();
            async move { caller.call("hook.answer", Value::Null, limit).await }
        });
        tokio::time::sleep(short).await;
        assert!(gone.try_recv().is_err());
        held.abort();
        let _ = held.await;
        drop(caller);
        tokio::time::timeout(limit, gone.recv()).await.unwrap();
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
}
